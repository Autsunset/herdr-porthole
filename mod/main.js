import { div, image, svg } from "gpui-kit";
import { Input, InputState, h_flex, v_flex } from "gpui-base";
import { checking, closeOverlay, focused, layout, machines, props, setShared, shared, spaces, theme } from "herdr";
import SheetTabs from "./sheet.js";
import { globe } from "./bar.js";
import { clearData, diagnose, openPage, tunnels } from "./runtime.js";
import { renderTunnels } from "./tunnels.js";
import { Preview } from "./preview.js";

export default class Porthole extends SheetTabs {
  init(_props, cx) {
    const options = props() || {};
    if (options.role === "chrome") return super.init(_props, cx);
    if (options.ticket) {
      this.preview = new Preview(options);
      if (!checking()) this.preview.load(cx, 1);
      return;
    }
    if (options.asset) return;
    const active = spaces().find(space => space.id === focused()?.space);
    this.bound = options.role === "browser" ? options.machine : options.machine || active?.machine;
    const available = this.hosts();
    this.machine = this.bound || (available.length === 1 ? available[0].name : null);
    this.address = InputState.new({ placeholder: "http://localhost:3000", value: options.url || "" });
    this.address.on("submit", (_, cx) => this.open("open", cx));
    this.routes = [];
    this.panel = options.role === "browser";
    if (this.panel && !checking()) this.request("list", null, cx);
    this.lines = [];
    if (options.missingRuntime) this.message = "未检测到 WebView2。系统浏览器只能转发远端回环地址，内网站点需要 WebView2。";
    if (!checking() && options.overlay) this.address.focus();
  }

  hosts() {
    return machines().filter(entry => entry.name && entry.layout === "ready");
  }

  async close() {
    this.refresh?.cancel();
    if (this.preview) await this.preview.cancel();
  }

  display(snapshot, cx, attempt = 0) {
    this.refresh?.cancel();
    this.refresh = null;
    this.routes = snapshot.routes || [];
    const waiting = this.routes.some(route => route.state === "connecting" || route.state === "stopping");
    const deadlines = this.routes.filter(route => route.state === "idle").map(route => route.remaining);
    const next = waiting && attempt < 3 ? [1, 4, 12][attempt] : Math.min(...deadlines);
    if (this.panel && Number.isFinite(next) && !checking()) {
      this.refresh = cx.timer.after(next * 1000 + 200, cx => {
        this.refresh = null;
        this.request("list", null, cx, attempt + 1);
      });
    }
  }

  request(action, id, cx, attempt = 0) {
    if (this.busy || checking()) return;
    this.busy = true;
    this.confirm = null;
    this.panel = true;
    cx.notify();
    cx.spawn(async cx => {
      try {
        this.display(await tunnels(action, id), cx, attempt);
        this.message = "";
      } catch (error) {
        this.message = String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  open(mode, cx) {
    if (this.busy || checking()) return;
    const url = this.address.value().trim();
    if (!url || !this.machine) {
      this.message = this.machine ? "请输入完整的 HTTP 或 HTTPS 地址。" : "请先切换到远程空间。";
      cx.notify();
      return;
    }
    if (mode !== "open" && !/^https?:\/\/(?:localhost|127\.0\.0\.1|\[::1\])(?::[0-9]+)?(?:[/?#]|$)/i.test(url)) {
      this.message = "系统浏览器和固定转发仅支持 localhost、127.0.0.1 或 [::1]。访问内网请使用「打开远程页面」。";
      cx.notify();
      return;
    }
    this.busy = true;
    this.message = "正在提交请求…";
    const overlay = props()?.overlay;
    cx.notify();
    cx.spawn(async cx => {
      try {
        const snapshot = await openPage(this.machine, url, mode);
        if (overlay && mode !== "forward") return closeOverlay(overlay);
        this.panel = true;
        this.display(snapshot, cx);
        this.message = mode === "forward" ? "已申请固定转发，关闭后可在此停止。" : "已提交请求。";
      } catch (error) {
        this.message = String(error.message || error).includes("WEBVIEW2_UNAVAILABLE")
          ? "未检测到 WebView2。远端回环地址可选用系统浏览器。" : String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  check(cx) {
    if (this.busy || checking()) return;
    this.busy = true;
    this.panel = false;
    this.refresh?.cancel();
    this.refresh = null;
    this.message = "正在检查本机环境…";
    cx.notify();
    cx.spawn(async cx => {
      try {
        this.lines = await diagnose(this.machine);
        this.message = layout()?.link_handlers?.includes("porthole")
          ? "当前布局已登记链接处理器。" : "当前布局未登记 Porthole。";
      } catch (error) {
        this.message = String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  clear(all, cx) {
    if (this.busy || checking()) return;
    const token = all ? "clear-all" : `clear-${this.machine}`;
    if (this.confirm !== token) {
      this.confirm = token;
      this.message = `再次点击确认清除${all ? "全部主机" : this.machine}的登录状态、历史记录和收藏夹。`;
      cx.notify();
      return;
    }
    this.confirm = null;
    this.busy = true;
    const machine = all ? null : this.machine;
    cx.spawn(async cx => {
      try {
        const count = await clearData(machine);
        this.message = `已清除 ${count} 份浏览数据。`;
      } catch (error) {
        this.message = String(error.message || error);
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  render(cx) {
    if (props()?.role === "chrome") return super.render(cx);
    if (this.preview) return this.preview.render();
    const colors = theme();
    const { asset, sourceLabel } = props() || {};
    const panel = v_flex().size_full().bg(colors.canvas).text_color(colors.foreground).text_size(13);
    if (asset) {
      const valid = typeof asset === "string" && /^cache\/porthole\/[a-f0-9]{64}\.(png|jpg|webp|gif)$/.test(asset);
      return panel.p(8).gap(6)
        .child(div().text_size(12).text_color(colors.muted).child(sourceLabel || "远程图片"))
        .child(valid ? div().flex_1().min_h(0).overflow_hidden().child(image(asset).size_full())
          : div().child("无效的图片缓存路径。"));
    }
    const button = (id, label, action, primary = false) => div().id(id).px(10).py(5)
      .bg(primary ? colors.solid : colors.surface)
      .text_color(primary ? colors.solid_foreground : colors.foreground)
      .hover(style => style.bg(colors.selected).text_color(colors.foreground))
      .on_click((_, cx) => action(cx)).child(label);
    const tab = props()?.role === "browser";
    const form = tab ? v_flex().w_full().max_w(960).gap(12).px(22).py(18) : panel;
    if (tab) panel.items_center().overflow_y_scrollbar();
    else panel.p(14).gap(9).overflow_y_scrollbar();
    form.child(h_flex().gap(9).items_center()
        .child(svg(globe).size(16).text_color(colors.muted))
        .child(div().font_semibold().child("远程浏览器"))
        .child(div().text_color(colors.accent).child(this.machine ? `SSH  /  ${this.machine}` : "请选择远程主机")));
    if (!this.bound) {
      const hosts = this.hosts();
      if (!hosts.length) form.child(div().text_color(colors.muted).child("暂时没有已连接的远程机器。请在 Herdr Machines 中连接后再试。"));
      if (hosts.length > 1 || !hosts.some(host => host.name === this.machine)) {
        form.child(h_flex().flex_wrap().gap(5).children(hosts.map(host =>
          button(`machine-${host.name}`, host.name, cx => {
            if (this.busy) return;
            this.machine = host.name;
            this.message = "";
            this.lines = [];
            this.address.focus();
            cx.notify();
          }, host.name === this.machine))));
      }
    }
    const keep = shared("porthole.persist") === true;
    form
      .child(Input.new(this.address).w_full())
      .child(h_flex().gap(6)
        .flex_wrap()
        .child(button("open", "打开远程页面", cx => this.open("open", cx), true))
        .child(button("external", "系统浏览器", cx => this.open("external", cx)))
        .child(button("forward", "固定转发", cx => this.open("forward", cx)))
        .child(button("routes", "SSH 隧道", cx => this.request("list", null, cx)))
        .child(button("check", "环境自检", cx => this.check(cx))))
      .child(h_flex().gap(6).flex_wrap()
        .child(button("mode", keep ? "浏览模式 · 保留登录" : "浏览模式 · 临时", cx => {
          setShared("porthole.persist", !keep);
          this.message = !keep ? "新页面将按主机保存登录、历史和收藏。" : "新页面将使用临时浏览环境。";
          this.confirm = null;
          cx.notify();
        }))
        .when(Boolean(this.machine), el => el.child(button("clear-host", "清除当前主机数据", cx => this.clear(false, cx))))
        .child(button("clear-all", "清除全部浏览数据", cx => this.clear(true, cx))))
      .child(div().text_color(colors.muted).text_size(12)
        .child("网页在独立窗口中打开 · 系统浏览器仅转发单端口，不隔离登录状态。"));
    if (this.message) form.child(div().child(this.message));
    if (this.panel) form.child(renderTunnels(this, colors, button));
    else for (const line of this.lines) form.child(div().text_color(colors.muted).child(line));
    return tab ? panel.child(form) : panel;
  }
}
