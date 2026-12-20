<img src="assets/porthole.png" alt="Porthole" width="88">

# Porthole · 舷窗

A window into your remote machines.

Windows x64 · `0.5.0-alpha.4`。在 Herdr 里打开本机和远程开发服务、管理 SSH 转发和预览文件。网页使用系统默认浏览器或 Porthole 独立多标签窗口。

## 从哪里打开

1. 点击右上角 **Browser**（Files 左边的地球），或在命令面板搜索 `Porthole`。首次打开时跟随当前空间。选「本机」或展开 SSH 列表，输入主机名的一部分后按 Enter 可选中第一项。
2. 输入 `localhost:3430`、`[::1]:5173`、`example.com` 或完整 HTTP(S) 地址后回车，也可以留空点「打开」。省略协议时普通域名默认 HTTPS，回环、内网和开发端口默认 HTTP，443 端口默认 HTTPS。加密的开发服务请写明 `https://`。
3. 终端中 **Ctrl+单击** HTTP(S) 链接时按来源终端选择主机。本机默认使用系统浏览器，SSH 默认使用 Porthole。齿轮内可分别切换，选择同时适用于面板和终端链接。SSH 选择系统浏览器时，`localhost`、`127.0.0.1`、`[::1]` 使用单端口转发，其他网址在本机直接打开。

### 浏览器

Porthole 标签栏空白处可拖动或双击最大化和还原。左右拖动标签可排序，中键单击任意标签可关闭。点击加号后直接输入网址并按 Enter。空白标签各自保留输入，提交前不创建网页控制器。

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

窗口标题标明主机和模式。齿轮内可选「临时浏览」或「保留登录」。默认临时，关闭该窗口后不保留收藏、历史或登录。本机使用独立配置，远程按机器身份和 SSH 目标隔离。清除持久数据前关闭对应窗口，再在设置内二次确认。**历史和收藏包含完整 URL，请勿把密钥或口令写入地址。**

### SSH 隧道

- 点击齿轮旁边的「SSH 隧道」图标可查看当前或全部主机，刷新、复制、打开、固定和停止转发。只管理本次 Herdr 下由 Porthole 建立的转发。最后一个标签关闭后释放浏览器，未固定 SSH 默认额外保留 30 秒，期间可以复用。新转发可选立即或 15/30/60/120 秒回收。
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
