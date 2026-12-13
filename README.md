<img src="assets/porthole.png" alt="Porthole" width="88">

# Porthole · 舷窗

A window into your remote machines.

Windows x64 · `0.5.0-alpha.3`。在 Herdr 里打开 Linux 开发服务、管理 SSH 转发和预览文件。运行不需要 Python、Pillow、Node.js 或 Rust。**Herdr 的「浏览器」标签负责选主机、输入地址和管理转发；网页在独立原生多标签窗口显示，并未嵌进 Herdr。**

## 从哪里打开

1. 在远程空间点击右上角 **Browser**（Files 左边的地球），再次点击会选中已有的「浏览器」标签。在本地空间可选已连接的机器。窄窗口可能只显示图标，或使用命令面板搜索 `Porthole`。
2. 确认 `SSH / 主机名`，输入完整地址，例如 `http://127.0.0.1:3430/`、`https://localhost:8443/`、`http://[::1]:5173/` 或有权访问的内网站点，按 Enter。地址栏的 `localhost` 是所选的 Linux 主机。打开空白控制台不启动 WebView2。
3. 在远程终端中 Ctrl+单击 HTTP(S) 链接，支持 `localhost`、`127.0.0.1`、`[::1]`，以及 `10.*`、`172.16–31.*`、`192.168.*`、IPv6 ULA、`.test` 和 `.internal`。公网链接和本地终端仍交给 Herdr，需要远程访问其他站点时手动输入。相同主机和模式共用窗口，不同主机分开。

### 浏览器

网页请求打开登录窗口时，Porthole 在同一主机、同一浏览环境中新建关联标签。支持先开空白页再跳转，以及网页标准的 `window.opener`、`postMessage` 和 `window.close()`。非用户直接触发的弹窗需要确认。Porthole 不代填密码或转交登录凭据。若是服务器程序自行启动桌面浏览器，或服务商要求使用独立系统浏览器，这不是网页弹窗，需使用服务本身支持的远程登录方式。

| 操作 | 快捷键 |
|---|---|
| 地址栏、导航、恢复当前地址 | Ctrl+L、Enter、Esc |
| 新建、关闭、切换标签 | Ctrl+T、Ctrl+W、Ctrl+Tab / Ctrl+Shift+Tab |
| 后退、前进、刷新 | Alt+Left / Right、Ctrl+R 或 F5 |
| 收藏或取消、历史 | Ctrl+D、Ctrl+H |
| 缩放、重置、开发者工具 | Ctrl+加减、Ctrl+0、F12 |
| 更多菜单、下载列表 | Alt+F、Ctrl+J |

网页右上角的「…」可复制原始地址、打开下载列表及开发者工具。对于远程回环服务，还可选择「固定转发并复制本地地址」或「系统浏览器打开」。复制本地地址会保留一条 SSH 转发，使用结束请在 Herdr 的 SSH 隧道面板取消固定或停止。请在下载完成后再关闭网页，已下载到 Windows 的文件不随浏览数据清理。

窗口标题标明主机和模式。打开新页面前可在 Herdr 中选择「临时」或「保留登录」。默认临时，关闭该窗口后不保留收藏、历史或登录。持久化按机器身份和 SSH 目标隔离，不会把会话 Cookie 改成长效 Cookie。清除持久数据前关闭对应窗口，再在控制台二次确认。**历史和收藏包含完整 URL，请勿把密钥或口令写入地址。**

### SSH 隧道

- 控制台支持当前/全部主机、刷新、复制、打开、固定、停止。只管理本次 Herdr 下由 Porthole 建立的转发。最后一个标签关闭后释放浏览器，未固定 SSH 默认额外保留 30 秒，期间可以复用。新转发可选立即或 15/30/60/120 秒回收。
- 「固定转发」为单个回环服务创建 `-L`，冲突时另选端口，可复制本地地址。浏览器的 `-D` 条目复制的是 SOCKS 代理地址，不是可在普通浏览器直接打开的页面地址。
- 「系统浏览器」是明确选择的单端口模式；关闭本地地址小窗后按设置回收，无法跟踪外部标签。它不提供主机 Cookie 隔离、全页面路由或跨端口保证。缺少 Runtime 时仍可选用，不会自动退回本地直连。

### 文件预览

在远程终端 Ctrl+单击绝对路径或相对路径，优先在来源窗格右侧打开。支持 PNG、JPEG、WebP、GIF、受限静态 SVG、PDF 分页及 UTF-8 的 Markdown、TXT、JSON、YAML、日志（纯文本）。滚轮缩放、拖动平移、双击适应；可刷新或取消。二进制文件上限 16 MiB，位图上限 2500 万像素；文本只读前 1 MiB。磁盘缓存位于 Herdr 的 `cache/porthole/v2`，按使用时间清理，预算 256 MiB。缓存包含本地文件副本。

## 安装

要求 Windows 10/11 x64、Herdr App/Core、Windows OpenSSH 客户端。网页需要 Edge WebView2 Runtime。验证环境见 `docs/performance.md`。SSH 主机需事先验证指纹，并可使用现有配置或 agent 非交互登录。预览要求 Linux 的 `sh`、`/proc` 和 GNU coreutils。

解压发行包，在包含 `scripts` 的目录执行。源码用户先按 `docs/development.md` 构建。首次安装请使用**独立 PowerShell**，正常退出 Herdr App、Porthole 后再操作：

```powershell
.\scripts\install.ps1 -SourceLayout main
```

已有 `ssh-links` 布局时改用 `.\scripts\install.ps1 -SourceLayout main-ssh-links`，不要两条都执行。安装器从指定布局生成 `main-porthole`，不覆盖来源布局或其他 Mod。启动 Herdr 后选择 `main-porthole`。旧插件不必启用；若要回滚旧版本，先保留旧布局、旧 Mod 和虚拟环境。

**已安装不要重复安装。** 正在使用 `main-porthole` 时，先关掉 Porthole 网页窗口、停止固定转发并等待延迟释放，再在 Herdr App 终端运行：

```powershell
.\scripts\install.ps1 -Action Update -Live
.\scripts\doctor.ps1
```

撤回最近一次更新：`.\scripts\install.ps1 -Action Rollback -Live`。也可退出应用，在独立 PowerShell 中去掉 `-Live` 更新或回滚。卸载前切回原布局，退出应用后运行 `.\scripts\install.ps1 -Action Uninstall`。首次安装的离线回滚等同卸载。卸载保留备份、缓存、用户修改过的布局和持久数据。如要删除登录数据，请先在控制台清除。

Herdr 根目录默认为 `$HOME\.config\herdr-app`，支持 `HERDR_APP_HOME`。备份在 `data\porthole\backups`。首次安装遇到占用的空目录时，先离开该目录，再使用 `-WaitForExit`。不要手工覆盖同名非空目录。若未显示按钮，检查诊断的 `ActiveLayout`、`BrowserButton`，并确认使用兼容的 `sheet-tabs` 布局。按钮适配失败时仍可使用命令面板。

## 边界

面向受信任的个人工作站和开发服务。SSH 路由不更改系统代理，不关闭证书验证。WebView2 参数不是操作系统级网络沙箱；本地回环监听也不提供用户级访问控制。限制、已验证场景及未验收项见 `docs/architecture.md`、`docs/performance.md`。真正内嵌需要上游支持，详见 `docs/upstream-native-view.md`。

项目许可证见 `LICENSE`，发行包第三方声明见 `licenses`。不分发 Herdr 上游标签栏源码或 WebView2 Runtime。
