use std::{
    io::{BufRead, BufReader},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver},
};

use crate::engine::system_command;

#[derive(Default)]
pub struct Dns {
    child: Option<Child>,
    ready: Option<Receiver<()>>,
    manual: bool,
    pub failure: Option<&'static str>,
    pub restore_failed: bool,
}

fn worker() -> std::process::Command {
    let mut command = system_command(r"WindowsPowerShell\v1.0\powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        include_str!("dns.ps1"),
    ]);
    command
}

impl Dns {
    pub fn recover(&mut self) {
        let snapshot = system_command("reg.exe")
            .args(["query", r"HKLM\SOFTWARE\DSDPI\DnsSession", "/v", "Snapshot"])
            .status();
        if self.restore_failed || snapshot.is_ok_and(|status| status.success()) {
            self.restore_failed = !worker()
                .env("DSDPI_RESTORE_ONLY", "1")
                .status()
                .is_ok_and(|status| status.success());
        }
    }

    pub fn start(&mut self) {
        if self.child.is_some() {
            return;
        }
        self.failure = None;
        let Ok(mut child) = worker()
            .env("DSDPI_RESTORE_ONLY", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        else {
            self.failure = Some("DNS yardımcısı başlatılamadı");
            return;
        };
        let output = child.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if line == "READY" {
                    let _ = sender.send(());
                }
            }
        });
        self.ready = Some(receiver);
        self.child = Some(child);
    }

    pub fn poll(&mut self) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        if let Ok(Some(status)) = child.try_wait() {
            self.restore_failed |= !matches!(status.code(), Some(0 | 2 | 4..=8));
            self.failure = Some(match status.code() {
                Some(4) => "DoH için yönetici izni gerekli",
                Some(5) => "Ağ bağdaştırıcısı veya DoH desteği bulunamadı",
                Some(6) => "Cloudflare DoH sunucusuna erişilemedi",
                Some(7) => "DNS ayarları yedeklenemedi",
                Some(8) => "DoH ayarlanamadı veya doğrulanamadı",
                _ => "DoH açılamadı · Tekrar dene",
            });
            self.manual = false;
            self.ready = None;
            self.child = None;
            return true;
        }
        if self
            .ready
            .as_ref()
            .is_some_and(|channel| channel.try_recv().is_ok())
        {
            self.ready = None;
            self.restore_failed = false;
            return true;
        }
        false
    }

    pub fn pending(&self) -> bool {
        self.ready.is_some()
    }

    pub fn toggle(&mut self) {
        if self.child.is_some() || self.restore_failed {
            self.shutdown();
        } else {
            self.start();
            self.manual = self.child.is_some();
        }
    }

    pub fn stop_auto(&mut self) {
        if !self.manual {
            self.shutdown();
        }
    }

    pub fn shutdown(&mut self) -> bool {
        self.manual = false;
        self.ready = None;
        if let Some(mut child) = self.child.take() {
            // EOF also reaches the helper if DSDPI crashes.
            drop(child.stdin.take());
            self.restore_failed = !matches!(
                child.wait().ok().and_then(|s| s.code()),
                Some(0 | 2 | 4..=8)
            );
        }
        if self.restore_failed {
            self.recover();
        }
        !self.restore_failed
    }

    pub fn label(&self) -> &'static str {
        if self.restore_failed {
            "DNS geri yüklenemedi · Tekrar dene"
        } else if self.pending() {
            "DoH kontrol ediliyor…"
        } else if self.child.is_some() {
            "Cloudflare DoH · Açık"
        } else if let Some(message) = self.failure {
            message
        } else {
            "Cloudflare DoH · Motorla açılır"
        }
    }
}

impl Drop for Dns {
    fn drop(&mut self) {
        self.shutdown();
    }
}
