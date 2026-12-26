//! Starts the agent in the session of the person at the console, with that person's rights.
use std::{
    ffi::c_void,
    fs::File,
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::FromRawHandle},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
            WAIT_OBJECT_0,
        },
        Security::SECURITY_ATTRIBUTES,
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Pipes::CreatePipe,
            RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken},
            Threading::{
                CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
                PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    },
    core::{HSTRING, PWSTR, w},
};

/// Long enough to close the sockets and restore the window sizes.
const STOP_TIMEOUT: Duration = Duration::from_secs(8);

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful call and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Environment(*mut c_void);

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: the block came from CreateEnvironmentBlock.
        let _ = unsafe { DestroyEnvironmentBlock(self.0) };
    }
}

pub struct Agent {
    process: Handle,
    /// The agent stops when this end of its stdin closes.
    stdin: Option<File>,
}

impl Agent {
    /// Runs `exe run --service --config <folder>\config.toml`. `exe` must be an absolute path.
    pub fn start(exe: &Path) -> Result<Self> {
        ensure!(exe.is_absolute() && exe.is_file(), "{} is missing", exe.display());
        let folder = exe.parent().context("the agent has no folder")?;
        let mut command: Vec<u16> = Vec::new();
        for part in [
            "\"".as_ref(),
            exe.as_os_str(),
            "\" run --service --config \"".as_ref(),
            folder.join("config.toml").as_os_str(),
            "\"".as_ref(),
        ] {
            command.extend(part.encode_wide());
        }
        command.push(0);

        // SAFETY: every pointer passed below refers to a local that outlives the call, and each
        // returned handle is checked and given exactly one owner.
        unsafe {
            let mut token = HANDLE::default();
            WTSQueryUserToken(WTSGetActiveConsoleSessionId(), &mut token)
                .context("nobody is logged in at the console")?;
            let token = Handle(token);

            let mut block = std::ptr::null_mut();
            CreateEnvironmentBlock(&mut block, Some(token.0), false).context("environment")?;
            let block = Environment(block);

            let inherit = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                bInheritHandle: true.into(),
                ..Default::default()
            };
            let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
            CreatePipe(&mut read, &mut write, Some(&inherit), 0).context("pipe")?;
            let read = Handle(read);
            let stdin = File::from_raw_handle(write.0);
            // If the agent also held the writing end, its stdin would never close.
            SetHandleInformation(write, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)).context("pipe")?;

            let mut desktop: Vec<u16> = w!("winsta0\\default").as_wide().to_vec();
            desktop.push(0);
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop.as_mut_ptr()),
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: read.0,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            CreateProcessAsUserW(
                Some(token.0),
                &HSTRING::from(exe),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                Some(block.0),
                &HSTRING::from(folder),
                &startup,
                &mut info,
            )
            .context("CreateProcessAsUser")?;
            drop(Handle(info.hThread));
            Ok(Self { process: Handle(info.hProcess), stdin: Some(stdin) })
        }
    }

    /// True when the agent has ended within `wait`.
    pub fn ended(&self, wait: Duration) -> bool {
        // SAFETY: the process handle is valid for as long as `self`.
        unsafe { WaitForSingleObject(self.process.0, wait.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    /// Asks the agent to stop, and ends it if it does not.
    pub fn stop(mut self) {
        self.stdin = None;
        if !self.ended(STOP_TIMEOUT) {
            // SAFETY: as above. The agent repairs window sizes at its next start.
            let _ = unsafe { TerminateProcess(self.process.0, 1) };
        }
    }
}
