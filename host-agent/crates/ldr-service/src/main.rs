//! Windows service that keeps `ldr-agent.exe` (next to this file) running for the logged-in user.
mod backoff;
mod launcher;

use std::{
    ffi::OsString,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use anyhow::Result;
use windows::{
    Win32::System::EventLog::{
        DeregisterEventSource, EVENTLOG_WARNING_TYPE, RegisterEventSourceW, ReportEventW,
    },
    core::{HSTRING, PCWSTR},
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};

use backoff::Backoff;
use launcher::Agent;

const NAME: &str = "MyLDRemote";

define_windows_service!(ffi_service_main, service_main);

fn main() -> Result<()> {
    Ok(service_dispatcher::start(NAME, ffi_service_main)?)
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(e) = run_service() {
        warn(&format!("the service failed: {e:#}"));
    }
}

fn run_service() -> Result<()> {
    let (stop, stopped) = mpsc::channel();
    let status = service_control_handler::register(NAME, move |event| match event {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(());
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let report = |state, wait_secs| {
        let accepted = match state {
            ServiceState::Running => ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            _ => ServiceControlAccept::empty(),
        };
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accepted,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::from_secs(wait_secs),
            process_id: None,
        })
    };
    report(ServiceState::Running, 0)?;
    let running = keep_running(&stopped);
    report(ServiceState::StopPending, 15)?;
    match running {
        Ok(Some(agent)) => agent.stop(),
        Ok(None) => {}
        Err(e) => warn(&format!("the service failed: {e:#}")),
    }
    report(ServiceState::Stopped, 0)?;
    Ok(())
}

/// Until the service is told to stop. Returns the agent that is running then.
fn keep_running(stopped: &Receiver<()>) -> Result<Option<Agent>> {
    let exe = std::env::current_exe()?.with_file_name("ldr-agent.exe");
    let mut backoff = Backoff::default();
    let mut last_error = String::new();
    let stop_within = |wait| stopped.recv_timeout(wait) != Err(RecvTimeoutError::Timeout);
    loop {
        let started = Instant::now();
        match Agent::start(&exe) {
            Ok(agent) => {
                last_error.clear();
                while !agent.ended(Duration::ZERO) {
                    if stop_within(Duration::from_millis(500)) {
                        return Ok(Some(agent));
                    }
                }
                warn("ldr-agent has ended and will be started again");
            }
            Err(e) => {
                // The same reason, such as nobody being logged in, is reported once.
                let error = format!("ldr-agent did not start: {e:#}");
                if error != last_error {
                    warn(&error);
                    last_error = error;
                }
            }
        }
        if stop_within(backoff.next(started.elapsed())) {
            return Ok(None);
        }
    }
}

/// Writes to the Windows application log.
fn warn(message: &str) {
    let text = HSTRING::from(message);
    // SAFETY: the strings outlive the calls and the source is closed once.
    unsafe {
        if let Ok(source) = RegisterEventSourceW(PCWSTR::null(), &HSTRING::from(NAME)) {
            let strings = [PCWSTR(text.as_ptr())];
            let _ =
                ReportEventW(source, EVENTLOG_WARNING_TYPE, 0, 0, None, 0, Some(&strings), None);
            let _ = DeregisterEventSource(source);
        }
    }
}
