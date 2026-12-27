use std::process::Child;

use crate::engine::system_command;

#[derive(Default)]
pub struct Dns {
    worker: Option<Child>,
    status: i32,
}

impl Dns {
    pub fn refresh(&mut self) {
        self.run("status");
    }

    fn run(&mut self, action: &str) {
        if self.pending() {
            return;
        }
        match system_command(r"WindowsPowerShell\v1.0\powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("dns.ps1"),
            ])
            .env("DSDPI_DNS_ACTION", action)
            .spawn()
        {
            Ok(child) => self.worker = Some(child),
            Err(_) => self.status = 2,
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(child) = &mut self.worker else {
            return false;
        };
        self.status = match child.try_wait() {
            Ok(None) => return false,
            Ok(Some(status)) => status.code().unwrap_or(2),
            Err(_) => 2,
        };
        self.worker = None;
        true
    }

    pub fn pending(&self) -> bool {
        self.worker.is_some()
    }

    pub fn toggle(&mut self) {
        self.run(match self.status {
            10 | 11 => "disable",
            0 | 6..=8 => "enable",
            _ => "status",
        });
    }

    pub fn label(&self) -> &'static str {
        if self.pending() {
            return "DNS kontrol ediliyor…";
        }
        match self.status {
            0 => "Cloudflare DoH · Aç",
            3 => "DNS geri yüklenemedi · Kontrol et",
            4 => "DoH için yönetici izni gerekli",
            5 => "Ağ veya DoH desteğini kontrol et",
            6 => "Cloudflare’a erişilemedi · Tekrar dene",
            7 => "DNS yedeklenemedi · Tekrar dene",
            8 => "DoH doğrulanamadı · Tekrar dene",
            9 => "Önceki ağ bağdaştırıcısını bağlayın",
            10 => "Cloudflare DoH açık · Kapat",
            11 => "Cloudflare DoH açık · Otomatik DNS’e dön",
            _ => "DNS okunamadı · Tekrar dene",
        }
    }
}
