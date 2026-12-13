use super::*;

#[cfg(unix)]
const MAOLAN_BURN_SOCKETPAIR_ENV: &str = "MAOLAN_BURN_SOCKETPAIR";
#[derive(Debug, Clone, Serialize)]
pub(crate) struct BurnGenerateRequest {
    pub(super) model: GenerateAudioModelOption,
    pub(super) prompt: String,
    pub(super) output_path: PathBuf,
    pub(super) tags: Option<String>,
    pub(super) backend: BurnBackendOption,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) acestep_lm: Option<GenerateAudioAceStepLmOption>,
    pub(super) cfg_scale: f32,
    pub(super) ode_steps: usize,
    pub(super) length: usize,
    pub(super) bpm: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) key_scale: Option<String>,
    pub(super) time_signature: Option<String>,
}

#[cfg(unix)]
pub(super) struct BurnProcessHandle {
    socket: std::os::unix::net::UnixStream,
    stderr_log: Arc<Mutex<Vec<String>>>,
    exit_status: Arc<Mutex<Option<std::process::ExitStatus>>>,
}

impl Maolan {
    #[cfg(unix)]
    pub(super) fn maolan_workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    #[cfg(unix)]
    pub(super) fn resolve_maolan_burn_binary_path(
        current_exe: Option<&Path>,
        _workspace_root: &Path,
    ) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(current_exe) = current_exe
            && let Some(parent) = current_exe.parent()
        {
            candidates.push(parent.join("maolan-generate"));
        }
        candidates.into_iter().find(|path| path.exists())
    }

    #[cfg(unix)]
    pub(super) fn maolan_burn_command() -> Command {
        let workspace_root = Self::maolan_workspace_root();

        if let Some(path) = Self::resolve_maolan_burn_binary_path(
            std::env::current_exe().ok().as_deref(),
            &workspace_root,
        ) {
            return Command::new(path);
        }
        Command::new("maolan-generate")
    }

    #[cfg(unix)]
    pub(super) fn resolve_maolan_vocal_binary_path(current_exe: Option<&Path>) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(current_exe) = current_exe
            && let Some(parent) = current_exe.parent()
        {
            candidates.push(parent.join("maolan-vocal"));
        }
        candidates.into_iter().find(|path| path.exists())
    }

    #[cfg(unix)]
    pub(super) fn maolan_vocal_command() -> Command {
        if let Some(path) =
            Self::resolve_maolan_vocal_binary_path(std::env::current_exe().ok().as_deref())
        {
            return Command::new(path);
        }
        Command::new("maolan-vocal")
    }

    #[cfg(unix)]
    pub(super) fn write_ipc_message<T: Serialize>(
        writer: &mut impl std::io::Write,
        value: &T,
    ) -> Result<(), String> {
        let payload =
            serde_json::to_vec(value).map_err(|e| format!("Failed to encode IPC request: {e}"))?;
        let len = u64::try_from(payload.len()).map_err(|_| "IPC payload too large".to_string())?;
        writer
            .write_all(&len.to_le_bytes())
            .map_err(|e| format!("Failed to write IPC request length: {e}"))?;
        writer
            .write_all(&payload)
            .map_err(|e| format!("Failed to write IPC request payload: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("Failed to flush IPC request: {e}"))?;
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn read_ipc_payload(reader: &mut impl std::io::Read) -> Result<Vec<u8>, String> {
        let mut len_bytes = [0_u8; 8];
        reader
            .read_exact(&mut len_bytes)
            .map_err(|e| format!("Failed to read IPC response length: {e}"))?;
        let len = usize::try_from(u64::from_le_bytes(len_bytes))
            .map_err(|_| "IPC response too large".to_string())?;
        let mut payload = vec![0_u8; len];
        reader
            .read_exact(&mut payload)
            .map_err(|e| format!("Failed to read IPC response payload: {e}"))?;
        Ok(payload)
    }

    #[cfg(unix)]
    pub(super) fn spawn_generate_process<T: serde::Serialize>(
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        Self::spawn_burn_process(Self::maolan_burn_command(), request)
    }

    #[cfg(unix)]
    pub(super) fn spawn_vocal_process<T: serde::Serialize>(
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        Self::spawn_burn_process(Self::maolan_vocal_command(), request)
    }

    #[cfg(unix)]
    pub(super) fn spawn_burn_process<T: serde::Serialize>(
        mut command: Command,
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        use std::io::{BufRead, BufReader};
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        use std::process::Stdio;

        let (mut parent, child) =
            UnixStream::pair().map_err(|e| format!("Failed to create socketpair: {e}"))?;

        let child_read = child
            .try_clone()
            .map_err(|e| format!("Failed to clone child socket: {e}"))?;
        let worker_name = command.get_program().to_string_lossy().into_owned();
        command.env(MAOLAN_BURN_SOCKETPAIR_ENV, "1");
        let mut process = command
            .stdin(Stdio::from(OwnedFd::from(child_read)))
            .stdout(Stdio::from(OwnedFd::from(child)))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to launch {worker_name}: {e}"))?;
        let pid = process.id();

        let stderr_log = Arc::new(Mutex::new(Vec::<String>::new()));
        let exit_status = Arc::new(Mutex::new(None));

        let stderr_log_bg = stderr_log.clone();
        let exit_status_bg = exit_status.clone();
        std::thread::spawn(move || {
            if let Some(stderr) = process.stderr.take() {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            if let Ok(mut log) = stderr_log_bg.lock() {
                                log.push(line);
                                if log.len() > 64 {
                                    let drop_count = log.len() - 64;
                                    log.drain(0..drop_count);
                                }
                            }
                        }
                        Err(_err) => {
                            break;
                        }
                    }
                }
            }
            let status = process.wait().ok();
            if let Ok(mut slot) = exit_status_bg.lock() {
                *slot = status;
            }
        });

        Self::write_ipc_message(&mut parent, request)?;

        Ok((
            pid,
            BurnProcessHandle {
                socket: parent,
                stderr_log,
                exit_status,
            },
        ))
    }

    #[cfg(unix)]
    pub(super) fn communicate_with_generate_process<F>(
        mut process: BurnProcessHandle,
        mut progress_callback: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, f32, &str),
    {
        use maolan_generate::GenerateError;
        use maolan_generate::GenerateProgress;
        use maolan_generate::GenerateResponseHeader;

        let header: GenerateResponseHeader;
        loop {
            let payload = match Self::read_ipc_payload(&mut process.socket) {
                Ok(payload) => payload,
                Err(err) => {
                    let stderr_tail = process
                        .stderr_log
                        .lock()
                        .ok()
                        .map(|log| log.join("\n"))
                        .unwrap_or_default();
                    let exit_status = process
                        .exit_status
                        .lock()
                        .ok()
                        .and_then(|status| *status)
                        .map(|status| status.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    let stderr_suffix = if stderr_tail.trim().is_empty() {
                        String::new()
                    } else {
                        format!("\nChild stderr:\n{stderr_tail}")
                    };
                    return Err(format!(
                        "{err}\nmaolan-generate exited before completing IPC (status: {exit_status}){stderr_suffix}"
                    ));
                }
            };

            match serde_json::from_slice::<GenerateProgress>(&payload) {
                Ok(progress) => {
                    progress_callback(&progress.phase, progress.progress, &progress.operation);
                    continue;
                }
                Err(_) => {
                    if let Ok(error) = serde_json::from_slice::<GenerateError>(&payload) {
                        return Err(error.error);
                    }
                    header = match serde_json::from_slice::<GenerateResponseHeader>(&payload) {
                        Ok(h) => h,
                        Err(err) => {
                            return Err(format!("Failed to decode IPC response payload: {err}"));
                        }
                    };
                    break;
                }
            }
        }

        drop(process.socket);
        let _ = header;
        Ok(())
    }

    #[cfg(not(unix))]
    pub(super) fn spawn_generate_process<T: serde::Serialize>(
        _request: &T,
    ) -> Result<(u32, ()), String> {
        Err("Generated audio via generate is only available on Unix platforms".to_string())
    }

    #[cfg(not(unix))]
    pub(super) fn communicate_with_generate_process<F>(
        _socket: (),
        _progress_callback: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, f32, &str),
    {
        Err("Generated audio via generate is only available on Unix platforms".to_string())
    }

    #[cfg(unix)]
    pub(super) fn communicate_with_vocal_process<F>(
        mut process: BurnProcessHandle,
        mut progress_callback: F,
    ) -> Result<maolan_vocal::ipc::VocalResponse, String>
    where
        F: FnMut(&str, f32, &str),
    {
        use maolan_vocal::ipc::{VocalError, VocalProgress, VocalResponse};

        let response: VocalResponse;
        loop {
            let payload = match Self::read_ipc_payload(&mut process.socket) {
                Ok(payload) => payload,
                Err(err) => {
                    let stderr_tail = process
                        .stderr_log
                        .lock()
                        .ok()
                        .map(|log| log.join("\n"))
                        .unwrap_or_default();
                    let exit_status = process
                        .exit_status
                        .lock()
                        .ok()
                        .and_then(|status| *status)
                        .map(|status| status.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    let stderr_suffix = if stderr_tail.trim().is_empty() {
                        String::new()
                    } else {
                        format!("\nChild stderr:\n{stderr_tail}")
                    };
                    return Err(format!(
                        "{err}\nmaolan-vocal exited before completing IPC (status: {exit_status}){stderr_suffix}"
                    ));
                }
            };

            if let Ok(progress) = serde_json::from_slice::<VocalProgress>(&payload) {
                progress_callback(&progress.phase, progress.progress, &progress.operation);
                continue;
            }
            if let Ok(error) = serde_json::from_slice::<VocalError>(&payload) {
                return Err(error.error);
            }
            response = match serde_json::from_slice::<VocalResponse>(&payload) {
                Ok(response) => response,
                Err(err) => {
                    return Err(format!("Failed to decode vocal IPC response: {err}"));
                }
            };
            break;
        }

        drop(process.socket);
        Ok(response)
    }

    #[cfg(not(unix))]
    pub(super) fn spawn_vocal_process<T: serde::Serialize>(
        _request: &T,
    ) -> Result<(u32, ()), String> {
        Err("Vocal conversion is only available on Unix platforms".to_string())
    }

    #[cfg(not(unix))]
    pub(super) fn communicate_with_vocal_process<F>(
        _socket: (),
        _progress_callback: F,
    ) -> Result<maolan_vocal::ipc::VocalResponse, String>
    where
        F: FnMut(&str, f32, &str),
    {
        Err("Vocal conversion is only available on Unix platforms".to_string())
    }
}
