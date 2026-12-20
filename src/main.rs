mod browser;
mod inbox;
mod input;
mod manager;
mod preview;
mod profile;
mod renderer;
mod route;

use manager::{Launch, Mode, Request};
use serde_json::{Value, json};
use std::{
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Command, Stdio},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Console::*, Threading::*},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct LaunchLock(OwnedHandle);

impl LaunchLock {
    fn new(owner: u32) -> Result<Self> {
        let name = route::wide(format!(r"Local\Porthole.v2.launch.{owner}"));
        let handle = route::owned(unsafe { CreateMutexW(null(), 0, name.as_ptr()) })?;
        match unsafe { WaitForSingleObject(handle.as_raw_handle(), 3000) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => Err("正在启动宿主，请稍后再试".into()),
        }
    }
}

impl Drop for LaunchLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.as_raw_handle());
        }
    }
}

fn start(owner: u32) -> Result<()> {
    let ready = inbox::Signal::ready(owner)?;
    ready.reset();
    unsafe {
        for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let handle = GetStdHandle(stream);
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
    let mut process = Command::new(std::env::current_exe()?)
        .arg("host")
        .arg(owner.to_string())
        .creation_flags(DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let events = [ready.handle(), process.as_raw_handle()];
    match unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, 3000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => {
            let _ = process.kill();
            let _ = process.wait();
            Err("启动 Porthole 宿主超时".into())
        }
        _ => Err("无法启动 Porthole 宿主".into()),
    }
}

fn invoke(owner: u32, request: Request) -> Result<Value> {
    let key = inbox::endpoint(owner);
    let bytes = serde_json::to_vec(&request)?;
    let _lock = LaunchLock::new(owner)?;
    let response = match inbox::exchange(&key, &bytes)? {
        Some(reply) => reply,
        None if matches!(request, Request::Open(_)) => {
            start(owner)?;
            inbox::exchange(&key, &bytes)?.ok_or("宿主未就绪")?
        }
        None if matches!(request, Request::List | Request::StopAll) => {
            return Ok(json!({"routes":[],"hostPid":null}));
        }
        None => return Err("转发已结束，请刷新".into()),
    };
    let value: Value = serde_json::from_slice(&response)?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_owned().into());
    }
    Ok(value)
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        return Err("用法: porthole doctor | open|external|forward SSH目标 URL | tunnels list|stop|stop-all|pin|unpin|show".into());
    };
    if command == "doctor" {
        println!("WebView2 {}", browser::version()?);
        return Ok(());
    }
    if command == "preview" {
        println!("{}", preview::run(&args[1..])?);
        return Ok(());
    }
    if command == "host" {
        return manager::run(args.get(1).ok_or("缺少宿主参数")?.parse()?);
    }
    if command == "renderer" {
        return renderer::entry();
    }
    let (owner, action) = match command.strip_prefix("herdr-") {
        Some(action) => (route::herdr_parent()?, action),
        None => (0, command.as_str()),
    };
    let request = match (action, &args[1..]) {
        ("clear-data", [local, confirm]) if local == "local" && confirm == "confirm" => {
            println!("{}", profile::clear(Some(&profile::local_key()))?);
            return Ok(());
        }
        ("clear-data", [target, identity, confirm]) if confirm == "confirm" => {
            let id = profile::key(identity, target)?;
            println!("{}", profile::clear(Some(&id))?);
            return Ok(());
        }
        ("clear-data", [all, confirm]) if all == "all" && confirm == "confirm" => {
            println!("{}", profile::clear(None)?);
            return Ok(());
        }
        (
            "open" | "experimental-open" | "external" | "forward" | "local" | "system",
            [target, address, options @ ..],
        ) => {
            let page = if address.trim().is_empty() && matches!(action, "local" | "open" | "system")
            {
                input::launch_page("about:blank")?
            } else {
                input::address(address)?
            };
            if action == "system" {
                browser::system(&page)?;
                println!("{{}}");
                return Ok(());
            }
            let mode = match action {
                "local" => Mode::Direct,
                "external" => Mode::External,
                "forward" => Mode::Forward,
                _ => Mode::Browser,
            };
            if mode != Mode::Direct {
                input::destination(target)?;
            }
            if matches!(mode, Mode::Browser | Mode::Direct) {
                browser::version().map_err(|error| format!("WEBVIEW2_UNAVAILABLE: {error}"))?;
            } else {
                route::Kind::local(&page)?;
            }
            let identity = options.get(1).unwrap_or(target).clone();
            let machine = serde_json::from_str::<(String, Option<String>)>(&identity)
                .map_or_else(|_| target.clone(), |(name, _)| name);
            let grace = options.get(2).map_or(Ok(30), |raw| raw.parse::<u32>())?;
            Request::Open(Launch {
                mode,
                target: target.clone(),
                machine,
                identity,
                address: page.to_string(),
                colors: options.first().cloned().unwrap_or_default(),
                grace,
                persistent: matches!(mode, Mode::Browser | Mode::Direct)
                    && options.get(3).is_some_and(|option| option == "persistent"),
            })
        }
        ("tunnels", [verb]) if verb == "list" => Request::List,
        ("tunnels", [verb]) if verb == "stop-all" => Request::StopAll,
        ("tunnels", [verb, id]) => match verb.as_str() {
            "pin" | "unpin" => Request::Pin {
                id: id.clone(),
                pinned: verb == "pin",
            },
            "show" => Request::Show { id: id.clone() },
            "stop" => Request::Stop { id: id.clone() },
            _ => return Err("无效的转发操作".into()),
        },
        _ => return Err("无效参数".into()),
    };
    println!("{}", invoke(owner, request)?);
    Ok(())
}

fn main() -> std::process::ExitCode {
    if let Err(error) = run() {
        eprintln!("Porthole: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
