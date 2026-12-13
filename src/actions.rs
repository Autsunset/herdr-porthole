use super::*;
use crate::{inbox::Signal, manager::Request};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows_sys::Win32::{
    System::{DataExchange::GetClipboardSequenceNumber, Threading::*},
    UI::Controls::EM_SETSEL,
};

pub const FINISHED: u32 = WM_APP + 1;
type Reply = std::result::Result<Option<url::Url>, String>;

#[derive(Default)]
pub struct Tools {
    pub scope: Option<(u32, String)>,
    reply: Option<Receiver<Reply>>,
}

impl Tools {
    pub fn busy(&self) -> bool {
        self.reply.is_some()
    }

    pub fn start(&mut self, page: url::Url, external: bool) -> Result<()> {
        if self.busy() {
            return Err("正在建立本地转发".into());
        }
        let (owner, id) = self.scope.clone().ok_or("没有绑定远程主机")?;
        Kind::local(&page)?;
        let thread = unsafe { GetCurrentThreadId() };
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("porthole-share".into())
            .spawn(move || {
                let result = share(owner, id, page, external).map_err(|error| error.to_string());
                if send.send(result).is_ok() {
                    unsafe {
                        PostThreadMessageW(thread, FINISHED, 0, 0);
                    }
                }
            })?;
        self.reply = Some(receive);
        Ok(())
    }

    pub fn finish(&mut self, hwnd: HWND) {
        let Some(reply) = &self.reply else { return };
        let result = match reply.try_recv() {
            Ok(value) => value,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("转发请求中断".to_owned()),
        };
        self.reply = None;
        match result {
            Ok(Some(page)) => copy(hwnd, page.as_str()),
            Ok(None) => (),
            Err(error) => warn(hwnd, &error),
        }
    }
}

pub(super) fn share(
    owner: u32,
    id: String,
    mut page: url::Url,
    external: bool,
) -> Result<Option<url::Url>> {
    let state = crate::invoke(
        owner,
        Request::Share {
            id,
            address: page.to_string(),
            external,
        },
    )?;
    let route_id = state["id"].as_str().ok_or("缺少转发标识")?;
    let ready = Signal::listening(route_id)?;
    let mut snapshot = crate::invoke(owner, Request::List)?;
    let lookup = |value: &serde_json::Value| {
        value["routes"]
            .as_array()
            .and_then(|routes| routes.iter().find(|item| item["id"] == route_id))
            .cloned()
    };
    if lookup(&snapshot).is_some_and(|item| item["state"] == "connecting") {
        if unsafe { WaitForSingleObject(ready.handle(), 18000) } != WAIT_OBJECT_0 {
            return Err("等待转发超时，请检查 SSH 隧道面板".into());
        }
        snapshot = crate::invoke(owner, Request::List)?;
    }
    let item = lookup(&snapshot).ok_or("转发已结束")?;
    if item["browser"] != false || item["state"] != "ready" {
        return Err(item["error"]
            .as_str()
            .unwrap_or("本地转发不可用")
            .to_owned()
            .into());
    }
    if external {
        return Ok(None);
    }
    let port = item["port"]
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())
        .filter(|port| *port != 0)
        .ok_or("未知本地端口")?;
    page.set_port(Some(port)).map_err(|_| "无效的本地地址")?;
    Ok(Some(page))
}

pub fn downloads(web: &ICoreWebView2) -> Result<()> {
    let dialog: ICoreWebView2_9 = web.cast()?;
    unsafe {
        let mut open = windows::core::BOOL::default();
        dialog.IsDefaultDownloadDialogOpen(&mut open)?;
        if open.as_bool() {
            dialog.CloseDefaultDownloadDialog()?;
        } else {
            dialog.OpenDefaultDownloadDialog()?;
        }
    }
    Ok(())
}

pub fn copy(hwnd: HWND, address: &str) {
    unsafe {
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide(address).as_ptr(),
            WS_CHILD | ES_READONLY as u32,
            0,
            0,
            0,
            0,
            hwnd,
            null_mut(),
            null_mut(),
            null(),
        );
        if !edit.is_null() {
            let sequence = GetClipboardSequenceNumber();
            SendMessageW(edit, EM_SETSEL, 0, -1);
            SendMessageW(edit, WM_COPY, 0, 0);
            DestroyWindow(edit);
            if GetClipboardSequenceNumber() != sequence {
                return;
            }
        }
    }
    warn(hwnd, "无法复制，请检查剪贴板或在 SSH 隧道面板重试。");
}

pub fn warn(hwnd: HWND, message: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide("Porthole · 舷窗").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}
