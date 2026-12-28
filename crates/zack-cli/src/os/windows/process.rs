//! Processes of this user, as far as the system tells about them.
use super::super::{Env, Started};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::Command,
    ptr::{null, null_mut},
};
use tokio::process::Child;
use windows_sys::{
    Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
    },
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, FILETIME, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
            LocalFree, SetHandleInformation, UNICODE_STRING, WAIT_TIMEOUT,
        },
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            Diagnostics::{
                Debug::ReadProcessMemory,
                ToolHelp::{
                    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                    TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                    Thread32Next,
                },
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
                CREATE_SUSPENDED, GetCurrentProcess, GetProcessTimes, OpenProcess, OpenThread,
                PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE, PROCESS_VM_READ, ResumeThread, THREAD_SUSPEND_RESUME,
                TerminateProcess, WaitForSingleObject,
            },
        },
        UI::Shell::CommandLineToArgvW,
    },
};

/// # Safety
/// Whoever gives the handle away does not use or close it any more.
unsafe fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: it is a handle, and the caller gave it away.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}
fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: this takes numbers and gives a new handle or none.
    unsafe { owned(OpenProcess(access, 0, pid)) }
}
/// Every process with its parent.
fn all() -> io::Result<HashMap<u32, u32>> {
    // SAFETY: this takes numbers and gives a new handle or none.
    let list = unsafe { owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) }?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = HashMap::new();
    // SAFETY: the list is open, and the entry knows its size.
    let mut more = unsafe { Process32FirstW(list.as_raw_handle(), &mut entry) };
    while more != 0 {
        found.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // SAFETY: the same.
        more = unsafe { Process32NextW(list.as_raw_handle(), &mut entry) };
    }
    Ok(found)
}
/// When a process began, in the ticks of the system, 100 ns each since 1601.
fn since(process: &OwnedHandle) -> io::Result<u64> {
    let mut times = [FILETIME::default(); 4];
    let [began, ended, kernel, user] = &mut times;
    // SAFETY: the handle is open, and these are places for the answers.
    if unsafe { GetProcessTimes(process.as_raw_handle(), began, ended, kernel, user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(u64::from(began.dwHighDateTime) << 32 | u64::from(began.dwLowDateTime))
}
/// `None` when it has ended. An ended process stays as long as somebody has a handle of it.
fn began(pid: u32) -> Option<io::Result<u64>> {
    let process = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE) {
        Ok(process) => process,
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => return Some(Err(e)),
        Err(_) => return None,
    };
    // SAFETY: the handle is open.
    let running = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_TIMEOUT;
    running.then(|| since(&process))
}

pub fn parent_id() -> u32 {
    parent(std::process::id()).unwrap_or_default()
}
/// Only one that began before its child. Numbers are used again, and nobody tells the child.
pub fn parent(pid: u32) -> Option<u32> {
    let parent = *all().ok()?.get(&pid)?;
    is_parent(parent, pid).then_some(parent)
}
fn is_parent(parent: u32, child: u32) -> bool {
    // 0 and 4 are the system itself.
    parent > 4
        && match (began(parent), began(child)) {
            (Some(Ok(parent)), Some(Ok(child))) => parent <= child,
            // One with more rights says nothing about itself.
            (Some(_), Some(_)) => true,
            _ => false,
        }
}
/// This system has no such thing.
pub fn group(_pid: u32) -> Option<u32> {
    None
}
/// The time is that of `began`, in the ticks of the system.
pub fn started(pid: u32) -> Started {
    match began(pid) {
        Some(Ok(at)) => Started::At(at.to_string()),
        Some(Err(_)) => Started::Unknown,
        None => Started::No,
    }
}
/// A process and when it began, because numbers are used again. `None` once it has ended.
pub fn born(pid: u32) -> Option<String> {
    Some(format!("{pid} {}", began(pid)?.ok()?))
}
/// The arguments and the environment with which a process of this user was started. It may have
/// changed neither, because no system tells that.
pub fn process(pid: u32) -> Option<(Vec<String>, Env)> {
    let all = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ);
    let few = || open(pid, PROCESS_QUERY_LIMITED_INFORMATION);
    let env = all.as_ref().ok().and_then(environment).unwrap_or_default();
    Some((arguments(&all.or_else(|_| few()).ok()?)?, env))
}
fn arguments(process: &OwnedHandle) -> Option<Vec<String>> {
    // The longest command line of the system, and its head. Aligned like the pointer in there.
    let mut line = vec![0_u64; (65_536 + 64) / 8];
    let size = size_of_val(line.as_slice()) as u32;
    // SAFETY: the handle is open, and the size is that of the buffer.
    let status = unsafe {
        NtQueryInformationProcess(
            process.as_raw_handle(),
            ProcessCommandLineInformation,
            line.as_mut_ptr().cast(),
            size,
            null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    // SAFETY: the call has put this at the start, and its text behind it in the same buffer.
    let words: Vec<u16> = unsafe {
        let head = line.as_ptr().cast::<UNICODE_STRING>().read();
        if head.Buffer.is_null() || head.Length == 0 {
            return Some(vec![]);
        }
        let words = std::slice::from_raw_parts(head.Buffer, usize::from(head.Length) / 2);
        words.iter().copied().chain([0]).collect()
    };
    let mut count = 0;
    // SAFETY: the line ends with NUL, and `count` is where the number goes.
    let args = unsafe { CommandLineToArgvW(words.as_ptr(), &mut count) };
    if args.is_null() {
        return None;
    }
    let arg = |n: usize| {
        // SAFETY: there are `count` pointers, and each leads to a text that ends with NUL.
        let text = unsafe {
            let at = *args.add(n);
            let len = (0..).take_while(|i| *at.add(*i) != 0).count();
            std::slice::from_raw_parts(at, len)
        };
        String::from_utf16_lossy(text)
    };
    let found = (0..count as usize).map(arg).collect();
    // SAFETY: the system asks for exactly this call, and `found` has copies.
    unsafe { LocalFree(args.cast()) };
    Some(found)
}
/// Out of the memory of the process. The places are those of 64 bit processes, also in the second
/// description that the system keeps of one with 32 bit.
fn environment(process: &OwnedHandle) -> Option<Env> {
    const PARAMETERS: usize = 0x20;
    const ENVIRONMENT: usize = 0x80;
    const LENGTH: usize = 0x3F0;
    if size_of::<usize>() != 8 {
        return None;
    }
    let mut about = PROCESS_BASIC_INFORMATION::default();
    // SAFETY: the handle is open, and the size is that of the place for the answer.
    let status = unsafe {
        NtQueryInformationProcess(
            process.as_raw_handle(),
            ProcessBasicInformation,
            (&raw mut about).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    let read = |from: usize, to: &mut [u8]| -> Option<()> {
        let mut len = 0;
        // SAFETY: the other process is only read, and the size is that of the buffer.
        let done = unsafe {
            ReadProcessMemory(
                process.as_raw_handle(),
                from as *const c_void,
                to.as_mut_ptr().cast(),
                to.len(),
                &mut len,
            )
        };
        (done != 0 && len == to.len()).then_some(())
    };
    let number = |from: usize| {
        let mut bytes = [0; 8];
        read(from, &mut bytes)?;
        usize::try_from(u64::from_le_bytes(bytes))
            .ok()
            .filter(|n| *n != 0)
    };
    let parameters = number(about.PebBaseAddress as usize + PARAMETERS)?;
    let (start, len) = (
        number(parameters + ENVIRONMENT)?,
        number(parameters + LENGTH)?,
    );
    let mut bytes = vec![0; len.min(1024 * 1024)];
    read(start, &mut bytes)?;
    let (words, _) = bytes.as_chunks::<2>();
    let words: Vec<u16> = words.iter().map(|w| u16::from_le_bytes(*w)).collect();
    let pair = |words: &[u16]| {
        let text = String::from_utf16_lossy(words);
        // Folders of the disks have names that begin with this sign.
        let at = text.char_indices().skip(1).find(|(_, c)| *c == '=')?.0;
        Some((text[..at].to_owned(), text[at + 1..].to_owned()))
    };
    let entries = words
        .split(|w| *w == 0)
        .take_while(|entry| !entry.is_empty());
    Some(entries.filter_map(pair).collect())
}

/// No window, and what happens in the console of the starter does not reach it. It does not hold
/// the output of this process open either.
pub fn own_group(command: &mut Command) -> &mut Command {
    keep_handles();
    command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
}
/// `own_group` for a process that leaves the job of this one. It does not start if the job forbids
/// that.
pub fn away(command: &mut Command) -> &mut Command {
    keep_handles();
    command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB)
}
/// Whether a job of somebody else can still end this process.
pub fn is_bound() -> bool {
    let mut bound = 0;
    // SAFETY: the first handle always is this process, and without a job it asks for any.
    let asked = unsafe { IsProcessInJob(GetCurrentProcess(), null_mut(), &mut bound) };
    asked == 0 || bound != 0
}
/// Whoever started this process may have given it handles that every child gets as well. Then a
/// reader of the output waits for a child that lives longer. std makes its own copies.
fn keep_handles() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: these are the handles of this process, or none, and then the call only fails.
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Ends what is in it when it is dropped, also when this process dies.
pub struct Job(OwnedHandle);
impl Job {
    /// `whole`: also what the process starts itself.
    pub fn new(whole: bool) -> io::Result<Self> {
        // SAFETY: without a name and rights this makes a new job for this process alone.
        let job = Self(unsafe { owned(CreateJobObjectW(null(), null())) }?);
        job.limit(match whole {
            true => JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            false => JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
        })?;
        Ok(job)
    }
    fn limit(&self, flags: u32) -> io::Result<()> {
        let mut limit = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limit.BasicLimitInformation.LimitFlags = flags;
        // SAFETY: the job is open, and the size is that of the form.
        let done = unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limit).cast(),
                size_of_val(&limit) as u32,
            )
        };
        match done {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
    pub fn take(&self, child: &Child) -> io::Result<()> {
        let process = child.raw_handle().ok_or(io::ErrorKind::NotFound)?;
        // SAFETY: both handles are open.
        match unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
    /// From now on nobody ends with it any more.
    pub fn release(&self) -> io::Result<()> {
        self.limit(0)
    }
}
/// Ends together with this process, whatever happens to it. What it starts itself lives on.
pub struct Tied(#[expect(dead_code, reason = "it acts when it is dropped")] Option<Job>);
pub fn tie(child: &Child) -> Tied {
    let job = Job::new(false).and_then(|job| job.take(child).map(|()| job));
    Tied(job.ok())
}

/// A line of shell that `Paused` needs before the program, if this system has no other way.
pub const GATE: Option<&str> = None;
/// A program that was started and does nothing yet. It ends when this process dies before `go`.
pub struct Paused {
    pid: u32,
    job: Job,
}
impl Paused {
    /// The command begins with `GATE`. It gets no input and has its `own_group`.
    pub fn start(command: &mut tokio::process::Command) -> io::Result<(Child, Self)> {
        let job = Job::new(true)?;
        keep_handles();
        command
            .stdin(std::process::Stdio::null())
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        let mut child = command.spawn()?;
        let pid = child.id().ok_or(io::ErrorKind::NotFound)?;
        if let Err(e) = job.take(&child) {
            // Nobody else would ever end it.
            let _ = child.start_kill();
            return Err(e);
        }
        Ok((child, Self { pid, job }))
    }
    /// An error means that nobody knows whether it began.
    pub async fn go(&mut self) -> io::Result<()> {
        self.job.release()?;
        resume(self.pid)
    }
}
/// It has one thread, because it has not begun yet.
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: this takes numbers and gives a new handle or none.
    let list = unsafe { owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) }?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: the list is open, and the entry knows its size.
    let mut more = unsafe { Thread32First(list.as_raw_handle(), &mut entry) };
    while more != 0 {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: this takes numbers and gives a new handle or none.
            let thread =
                unsafe { owned(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID)) }?;
            // SAFETY: the handle is open.
            return match unsafe { ResumeThread(thread.as_raw_handle()) } {
                u32::MAX => Err(io::Error::last_os_error()),
                _ => Ok(()),
            };
        }
        // SAFETY: the same.
        more = unsafe { Thread32Next(list.as_raw_handle(), &mut entry) };
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Ends a process with everything that it started, and what that started. Without `hard` it does
/// nothing: this system has no way to ask a program without a window to end.
pub async fn end(pid: u32, hard: bool) {
    if hard {
        let _ = tokio::task::spawn_blocking(move || end_tree(pid)).await;
    }
}
fn end_tree(pid: u32) {
    let mut open = vec![pid];
    let mut seen = HashSet::from([std::process::id()]);
    let all = all().unwrap_or_default();
    while let Some(pid) = open.pop() {
        if !seen.insert(pid) {
            continue;
        }
        // Before it ends, because afterwards nobody can tell whose child is whose.
        let children = all.iter().filter(|(_, parent)| **parent == pid);
        open.extend(
            children
                .map(|(child, _)| *child)
                .filter(|c| is_parent(pid, *c)),
        );
        if let Ok(process) = self::open(pid, PROCESS_TERMINATE) {
            // SAFETY: the handle is open. Whoever calls this means exactly this process.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
    }
}
