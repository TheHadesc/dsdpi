use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui::AsyncApp;
use reqwest::Url;

use crate::{
    controller::Controller,
    engine::{Level, Motor, Profile},
    probe, window,
};

const STARTUP_SETTLE: Duration = Duration::from_millis(600);
const BASELINE_PROBES: usize = 2;
const VERIFY_PROBES: usize = 3;
const CANCELLED_MESSAGE: &str = "Tam tarama iptal edildi.";
const BASELINE_REACHABLE_MESSAGE: &str = "Motorsuz HTTPS erişimi var. Profil taraması gerekmiyor.";

const ALL_PROFILES: [Profile; 6] = [
    Profile {
        motor: Motor::GoodbyeDpi,
        level: Level::Light,
    },
    Profile {
        motor: Motor::GoodbyeDpi,
        level: Level::Balanced,
    },
    Profile {
        motor: Motor::GoodbyeDpi,
        level: Level::Full,
    },
    Profile {
        motor: Motor::Zapret,
        level: Level::Light,
    },
    Profile {
        motor: Motor::Zapret,
        level: Level::Balanced,
    },
    Profile {
        motor: Motor::Zapret,
        level: Level::Full,
    },
];

pub enum Outcome {
    AlreadyReachable,
    Found(Profile),
    NoMatch,
    Cancelled,
}

async fn try_profiles(
    backend: &impl Backend,
    motor: Motor,
    cancel: &Cell<bool>,
) -> Result<Outcome, String> {
    if baseline_reachable(backend, cancel, BASELINE_PROBES).await? {
        return Ok(Outcome::AlreadyReachable);
    }
    for level in Level::ALL.into_iter().rev() {
        if backend_interrupted(backend, cancel) {
            return Ok(Outcome::Cancelled);
        }
        let profile = Profile::new(motor, level);
        backend.start_profile(profile);
        if backend.active_profile() == Some(profile) {
            backend.wait_startup().await;
        }
        if backend_interrupted(backend, cancel) {
            return Ok(Outcome::Cancelled);
        }
        if !backend.profile_running(profile) {
            return Err("Test motoru başlatılamadı veya kapandı.".into());
        }
        if verify_profile_reachable(backend, profile, cancel, 2).await? {
            return Ok(Outcome::Found(profile));
        }
        if !backend.stop() {
            return Err("Test motoru durdurulamadı.".into());
        }
    }
    Ok(if backend_interrupted(backend, cancel) {
        Outcome::Cancelled
    } else {
        Outcome::NoMatch
    })
}

async fn run_with<B: Backend>(
    backend: &B,
    motor: Motor,
    cancel: Rc<Cell<bool>>,
) -> Result<Outcome, String> {
    if backend_interrupted(backend, &cancel) {
        return Ok(Outcome::Cancelled);
    }
    let previous = backend.active_profile();
    if previous.is_some() && !backend.stop() {
        return Err("Mevcut motor durdurulamadı.".into());
    }

    let result = try_profiles(backend, motor, &cancel).await;
    if !backend.accepting_actions() {
        let _ = backend.stop();
        return Ok(Outcome::Cancelled);
    }
    if backend.stop_failed() || !backend.stop() {
        return Err("Test motoru durdurulamadı. Önceki bağlantı geri yüklenemedi.".into());
    }
    if let Some(previous) = previous {
        backend.start_profile(previous);
        if !backend.profile_running(previous) {
            return Err("Önceki bağlantı yeniden başlatılamadı.".into());
        }
    }
    if backend_interrupted(backend, &cancel) {
        return Ok(Outcome::Cancelled);
    }
    result
}

pub async fn run(
    cx: &AsyncApp,
    controller: Rc<RefCell<Controller>>,
    url: Url,
    motor: Motor,
    cancel: Rc<Cell<bool>>,
) -> Result<Outcome, String> {
    let backend = LiveBackend {
        cx,
        controller: &controller,
        url: &url,
    };
    run_with(&backend, motor, cancel).await
}

trait Backend {
    fn accepting_actions(&self) -> bool;
    fn active_profile(&self) -> Option<Profile>;
    fn stop_failed(&self) -> bool;
    fn start_profile(&self, profile: Profile);
    fn profile_running(&self, profile: Profile) -> bool;
    fn stop(&self) -> bool;
    async fn wait_startup(&self);
    async fn probe(&self) -> Result<bool, String>;
}

struct LiveBackend<'a> {
    cx: &'a AsyncApp,
    controller: &'a RefCell<Controller>,
    url: &'a Url,
}

impl Backend for LiveBackend<'_> {
    fn accepting_actions(&self) -> bool {
        window::accepting_actions()
    }

    fn active_profile(&self) -> Option<Profile> {
        self.controller.borrow().active_profile()
    }

    fn stop_failed(&self) -> bool {
        self.controller.borrow().stop_failed
    }

    fn start_profile(&self, profile: Profile) {
        self.controller.borrow_mut().start_profile(profile);
    }

    fn profile_running(&self, profile: Profile) -> bool {
        self.controller.borrow().profile_running(profile)
    }

    fn stop(&self) -> bool {
        self.controller.borrow_mut().stop()
    }

    async fn wait_startup(&self) {
        self.cx.background_executor().timer(STARTUP_SETTLE).await;
    }

    async fn probe(&self) -> Result<bool, String> {
        let url = self.url.clone();
        self.cx
            .background_executor()
            .spawn(async move { probe::reachable(&url) })
            .await
    }
}

fn backend_interrupted<B: Backend>(backend: &B, cancel: &Cell<bool>) -> bool {
    cancel.get() || !backend.accepting_actions()
}

async fn baseline_reachable<B: Backend>(
    backend: &B,
    cancel: &Cell<bool>,
    attempts: usize,
) -> Result<bool, String> {
    for _ in 0..attempts {
        if backend_interrupted(backend, cancel) {
            return Ok(false);
        }
        if !backend.probe().await? {
            return Ok(false);
        }
    }
    Ok(!backend_interrupted(backend, cancel))
}

async fn verify_profile_reachable<B: Backend>(
    backend: &B,
    profile: Profile,
    cancel: &Cell<bool>,
    attempts: usize,
) -> Result<bool, String> {
    for _ in 0..attempts {
        if backend_interrupted(backend, cancel) || !backend.profile_running(profile) {
            return Ok(false);
        }
        if !backend.probe().await? {
            return Ok(false);
        }
        if backend_interrupted(backend, cancel) || !backend.profile_running(profile) {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn scan_blockcheck<B: Backend>(
    backend: &B,
    cancel: &Cell<bool>,
    progress: &Cell<usize>,
) -> Result<Vec<Profile>, String> {
    if baseline_reachable(backend, cancel, BASELINE_PROBES).await? {
        return Err(BASELINE_REACHABLE_MESSAGE.into());
    }
    if backend_interrupted(backend, cancel) {
        return Err(CANCELLED_MESSAGE.into());
    }

    let mut working = Vec::new();
    let mut tested_any = false;

    for (index, profile) in ALL_PROFILES.into_iter().enumerate() {
        if backend_interrupted(backend, cancel) {
            return Err(CANCELLED_MESSAGE.into());
        }
        progress.set(index + 1);
        backend.start_profile(profile);
        if backend_interrupted(backend, cancel) {
            return Err(CANCELLED_MESSAGE.into());
        }
        if backend.active_profile() == Some(profile) {
            backend.wait_startup().await;
        }
        if backend_interrupted(backend, cancel) {
            return Err(CANCELLED_MESSAGE.into());
        }
        if !backend.profile_running(profile) {
            if !backend.stop() {
                return Err("Test motoru durdurulamadı.".into());
            }
            continue;
        }

        let reachable = verify_profile_reachable(backend, profile, cancel, VERIFY_PROBES).await?;
        if backend_interrupted(backend, cancel) {
            return Err(CANCELLED_MESSAGE.into());
        }
        if backend.profile_running(profile) {
            tested_any = true;
            if reachable {
                working.push(profile);
            }
        }
        if !backend.stop() {
            return Err("Test motoru durdurulamadı.".into());
        }
    }

    if backend_interrupted(backend, cancel) {
        return Err(CANCELLED_MESSAGE.into());
    }
    if !tested_any {
        return Err("Hiçbir test motoru başlatılamadı veya çalışır durumda kalmadı.".into());
    }
    Ok(working)
}

async fn blockcheck_with<B: Backend>(
    backend: &B,
    cancel: Rc<Cell<bool>>,
    progress: Rc<Cell<usize>>,
) -> Result<Vec<Profile>, String> {
    if backend_interrupted(backend, &cancel) {
        return Err(CANCELLED_MESSAGE.into());
    }
    progress.set(0);
    let previous = backend.active_profile();
    if previous.is_some() && !backend.stop() {
        return Err("Mevcut motor durdurulamadı.".into());
    }

    let result = scan_blockcheck(backend, &cancel, &progress).await;
    if !backend.accepting_actions() {
        let _ = backend.stop();
        return Err(CANCELLED_MESSAGE.into());
    }
    if backend.stop_failed() || !backend.stop() {
        return Err("Test motoru durdurulamadı. Önceki bağlantı geri yüklenemedi.".into());
    }
    if let Some(previous) = previous {
        backend.start_profile(previous);
        if !backend.profile_running(previous) {
            return Err("Önceki bağlantı yeniden başlatılamadı.".into());
        }
    }
    if backend_interrupted(backend, &cancel) {
        return Err(CANCELLED_MESSAGE.into());
    }
    result
}

pub async fn blockcheck(
    cx: &AsyncApp,
    controller: Rc<RefCell<Controller>>,
    url: Url,
    cancel: Rc<Cell<bool>>,
    progress: Rc<Cell<usize>>,
) -> Result<Vec<Profile>, String> {
    let backend = LiveBackend {
        cx,
        controller: &controller,
        url: &url,
    };
    blockcheck_with(&backend, cancel, progress).await
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::*;

    struct FakeState {
        active: Option<Profile>,
        running: bool,
        stop_failed: bool,
        fail_starts: Vec<Profile>,
        crash_on_wait: Vec<Profile>,
        crash_after_probes: Vec<(Profile, usize)>,
        probe_plan: Vec<(Option<Profile>, VecDeque<Result<bool, String>>)>,
        started_profiles: Vec<Profile>,
        progress_at_start: Vec<usize>,
        probed: Vec<Option<Profile>>,
        probe_count_for_active: usize,
        on_wait: Option<(Profile, Box<dyn FnOnce()>)>,
    }

    struct FakeBackend {
        accepting: Rc<Cell<bool>>,
        progress: Rc<Cell<usize>>,
        state: RefCell<FakeState>,
    }

    impl FakeBackend {
        fn new(previous: Option<Profile>, progress: Rc<Cell<usize>>) -> Self {
            Self {
                accepting: Rc::new(Cell::new(true)),
                progress,
                state: RefCell::new(FakeState {
                    active: previous,
                    running: previous.is_some(),
                    stop_failed: false,
                    fail_starts: Vec::new(),
                    crash_on_wait: Vec::new(),
                    crash_after_probes: Vec::new(),
                    probe_plan: Vec::new(),
                    started_profiles: Vec::new(),
                    progress_at_start: Vec::new(),
                    probed: Vec::new(),
                    probe_count_for_active: 0,
                    on_wait: None,
                }),
            }
        }

        fn set_probes(&self, profile: Option<Profile>, results: impl IntoIterator<Item = bool>) {
            let queue = results.into_iter().map(Ok).collect();
            self.state.borrow_mut().probe_plan.push((profile, queue));
        }
    }

    impl Backend for FakeBackend {
        fn accepting_actions(&self) -> bool {
            self.accepting.get()
        }

        fn active_profile(&self) -> Option<Profile> {
            self.state.borrow().active
        }

        fn stop_failed(&self) -> bool {
            self.state.borrow().stop_failed
        }

        fn start_profile(&self, profile: Profile) {
            let mut state = self.state.borrow_mut();
            if state.active.is_some() {
                return;
            }
            state.started_profiles.push(profile);
            state.progress_at_start.push(self.progress.get());
            state.probe_count_for_active = 0;
            if let Some(pos) = state.fail_starts.iter().position(|p| *p == profile) {
                state.fail_starts.remove(pos);
                return;
            }
            state.active = Some(profile);
            state.running = true;
        }

        fn profile_running(&self, profile: Profile) -> bool {
            let state = self.state.borrow();
            state.active == Some(profile) && state.running
        }

        fn stop(&self) -> bool {
            let mut state = self.state.borrow_mut();
            state.active = None;
            state.running = false;
            state.stop_failed = false;
            true
        }

        async fn wait_startup(&self) {
            let hook = {
                let mut state = self.state.borrow_mut();
                if let Some(active) = state.active {
                    if let Some(pos) = state.crash_on_wait.iter().position(|p| *p == active) {
                        state.crash_on_wait.remove(pos);
                        state.running = false;
                    }
                    if state
                        .on_wait
                        .as_ref()
                        .is_some_and(|(target, _)| *target == active)
                    {
                        state.on_wait.take().map(|(_, hook)| hook)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(hook) = hook {
                hook();
            }
        }

        async fn probe(&self) -> Result<bool, String> {
            let mut state = self.state.borrow_mut();
            let active = state.active;
            state.probed.push(active);
            state.probe_count_for_active += 1;
            let count = state.probe_count_for_active;
            if let Some(profile) = active {
                if let Some(pos) = state
                    .crash_after_probes
                    .iter()
                    .position(|(p, at)| *p == profile && *at == count)
                {
                    state.crash_after_probes.remove(pos);
                    state.running = false;
                }
            }
            for (target, queue) in &mut state.probe_plan {
                if *target == active {
                    if let Some(next) = queue.pop_front() {
                        return next;
                    }
                }
            }
            Ok(false)
        }
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut cx = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("offline test future unexpectedly yielded Pending"),
        }
    }

    #[test]
    fn blockcheck_scans_all_six_profiles_light_to_full_records_all_working_and_restores_previous() {
        let previous = Profile::new(Motor::Zapret, Level::Balanced);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [false]);
        backend.set_probes(
            Some(Profile::new(Motor::GoodbyeDpi, Level::Light)),
            [true; VERIFY_PROBES],
        );
        backend.set_probes(
            Some(Profile::new(Motor::GoodbyeDpi, Level::Balanced)),
            [true, false],
        );
        backend.set_probes(Some(Profile::new(Motor::GoodbyeDpi, Level::Full)), [false]);
        backend.set_probes(
            Some(Profile::new(Motor::Zapret, Level::Light)),
            [true; VERIFY_PROBES],
        );
        backend.set_probes(Some(Profile::new(Motor::Zapret, Level::Balanced)), [false]);
        backend.set_probes(
            Some(Profile::new(Motor::Zapret, Level::Full)),
            [true; VERIFY_PROBES],
        );

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(
            result,
            Ok(vec![
                Profile::new(Motor::GoodbyeDpi, Level::Light),
                Profile::new(Motor::Zapret, Level::Light),
                Profile::new(Motor::Zapret, Level::Full),
            ])
        );
        assert_eq!(progress.get(), 6);

        let state = backend.state.borrow();
        assert_eq!(&state.started_profiles[..6], &ALL_PROFILES);
        assert_eq!(&state.progress_at_start[..6], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(state.active, Some(previous));
        assert!(state.running);
        assert_eq!(
            state
                .probed
                .iter()
                .filter(|p| **p == Some(Profile::new(Motor::GoodbyeDpi, Level::Light)))
                .count(),
            VERIFY_PROBES
        );
        assert_eq!(
            state
                .probed
                .iter()
                .filter(|p| **p == Some(Profile::new(Motor::GoodbyeDpi, Level::Balanced)))
                .count(),
            2
        );
    }

    #[test]
    fn blockcheck_fails_when_baseline_is_reachable_without_claiming_profiles() {
        let previous = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(99));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [true; BASELINE_PROBES]);

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(result, Err(BASELINE_REACHABLE_MESSAGE.into()));
        assert_eq!(progress.get(), 0);

        let state = backend.state.borrow();
        assert_eq!(state.probed, vec![None; BASELINE_PROBES]);
        assert_eq!(state.started_profiles, vec![previous]);
        assert_eq!(state.active, Some(previous));
        assert!(state.running);
    }

    #[test]
    fn blockcheck_continues_past_individual_startup_failures_and_early_exits() {
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(None, progress.clone());

        {
            let mut state = backend.state.borrow_mut();
            state.fail_starts.extend([
                Profile::new(Motor::GoodbyeDpi, Level::Light),
                Profile::new(Motor::Zapret, Level::Balanced),
            ]);
            state
                .crash_on_wait
                .push(Profile::new(Motor::GoodbyeDpi, Level::Balanced));
            state
                .crash_after_probes
                .push((Profile::new(Motor::Zapret, Level::Light), 1));
        }

        backend.set_probes(None, [false]);
        backend.set_probes(
            Some(Profile::new(Motor::GoodbyeDpi, Level::Full)),
            [true; VERIFY_PROBES],
        );
        backend.set_probes(
            Some(Profile::new(Motor::Zapret, Level::Light)),
            [true; VERIFY_PROBES],
        );
        backend.set_probes(
            Some(Profile::new(Motor::Zapret, Level::Full)),
            [true; VERIFY_PROBES],
        );

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(
            result,
            Ok(vec![
                Profile::new(Motor::GoodbyeDpi, Level::Full),
                Profile::new(Motor::Zapret, Level::Full),
            ])
        );
        assert_eq!(progress.get(), 6);

        let state = backend.state.borrow();
        assert_eq!(state.started_profiles, ALL_PROFILES);
        assert_eq!(state.active, None);
    }

    #[test]
    fn blockcheck_returns_err_when_every_profile_fails_to_start() {
        let previous = Profile::new(Motor::GoodbyeDpi, Level::Light);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.state.borrow_mut().fail_starts.extend(ALL_PROFILES);
        backend.set_probes(None, [false]);

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert!(result.is_err());
        assert_eq!(progress.get(), 6);

        let state = backend.state.borrow();
        assert_eq!(state.active, Some(previous));
        assert!(state.running);
    }

    #[test]
    fn blockcheck_aborts_on_cancellation_without_saving_partial_profiles_and_restores_previous() {
        let previous = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [false]);
        backend.set_probes(
            Some(Profile::new(Motor::GoodbyeDpi, Level::Light)),
            [true; VERIFY_PROBES],
        );
        let cancel_on_wait = cancel.clone();
        backend.state.borrow_mut().on_wait = Some((
            Profile::new(Motor::GoodbyeDpi, Level::Balanced),
            Box::new(move || cancel_on_wait.set(true)),
        ));

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(result, Err(CANCELLED_MESSAGE.into()));
        assert_eq!(progress.get(), 2);

        let state = backend.state.borrow();
        assert_eq!(
            state.started_profiles,
            vec![
                Profile::new(Motor::GoodbyeDpi, Level::Light),
                Profile::new(Motor::GoodbyeDpi, Level::Balanced),
                previous,
            ]
        );
        assert_eq!(state.active, Some(previous));
        assert!(state.running);
    }

    #[test]
    fn blockcheck_stops_without_restarting_previous_when_app_is_quitting() {
        let previous = Profile::new(Motor::Zapret, Level::Full);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [false]);
        let accepting = backend.accepting.clone();
        backend.state.borrow_mut().on_wait = Some((
            Profile::new(Motor::GoodbyeDpi, Level::Light),
            Box::new(move || accepting.set(false)),
        ));

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(result, Err(CANCELLED_MESSAGE.into()));
        assert_eq!(progress.get(), 1);

        let state = backend.state.borrow();
        assert_eq!(
            state.started_profiles,
            vec![Profile::new(Motor::GoodbyeDpi, Level::Light)]
        );
        assert_eq!(state.active, None);
    }

    #[test]
    fn blockcheck_reports_restore_failure_when_previous_engine_cannot_restart() {
        let previous = Profile::new(Motor::GoodbyeDpi, Level::Full);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [false]);
        backend.set_probes(
            Some(Profile::new(Motor::GoodbyeDpi, Level::Light)),
            [true; VERIFY_PROBES],
        );
        backend
            .state
            .borrow_mut()
            .fail_starts
            .extend([previous, previous]);

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert_eq!(result, Err("Önceki bağlantı yeniden başlatılamadı.".into()));
        assert_eq!(backend.state.borrow().active, None);
    }

    #[test]
    fn run_stops_active_test_engine_without_restarting_previous_when_app_is_quitting() {
        let previous = Profile::new(Motor::Zapret, Level::Full);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress);

        backend.set_probes(None, [false]);
        let accepting = backend.accepting.clone();
        backend.state.borrow_mut().on_wait = Some((
            Profile::new(Motor::GoodbyeDpi, Level::Light),
            Box::new(move || accepting.set(false)),
        ));

        let result = block_on(run_with(&backend, Motor::GoodbyeDpi, cancel));
        assert!(matches!(result, Ok(Outcome::Cancelled)));

        let state = backend.state.borrow();
        assert_eq!(
            state.started_profiles,
            vec![Profile::new(Motor::GoodbyeDpi, Level::Light)]
        );
        assert_eq!(state.active, None);
    }

    #[test]
    fn blockcheck_returns_err_when_every_profile_crashes_during_probe() {
        let previous = Profile::new(Motor::Zapret, Level::Balanced);
        let cancel = Rc::new(Cell::new(false));
        let progress = Rc::new(Cell::new(0));
        let backend = FakeBackend::new(Some(previous), progress.clone());

        backend.set_probes(None, [false]);
        {
            let mut state = backend.state.borrow_mut();
            for profile in ALL_PROFILES {
                state.crash_after_probes.push((profile, 1));
            }
        }
        for profile in ALL_PROFILES {
            backend.set_probes(Some(profile), [true; VERIFY_PROBES]);
        }

        let result = block_on(blockcheck_with(&backend, cancel, progress.clone()));
        assert!(result.is_err());
        assert_eq!(progress.get(), 6);

        let state = backend.state.borrow();
        assert_eq!(state.active, Some(previous));
        assert!(state.running);
    }
}
