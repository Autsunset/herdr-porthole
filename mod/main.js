import { div, image, svg } from "gpui-kit";
import { Input, InputState, h_flex, v_flex } from "gpui-base";
import { checking, closeOverlay, focused, layout, machines, props, setShared, shared, spaces, theme } from "herdr";
import SheetTabs from "./sheet.js";
import { globe } from "./bar.js";
import { browserMode, clearData, diagnose, openPage, setBrowserMode, sshMachines, tunnels } from "./runtime.js";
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
    this.machine = options.machine === undefined ? active?.machine || null : options.machine;
    this.address = InputState.new({ placeholder: "输入网址，或留空打开新标签页", value: options.url || "" });
    this.address.on("submit", (_, cx) => this.open(browserMode(this.machine), cx));
    this.filter = InputState.new({ placeholder: "搜索 SSH 主机" });
    this.filter.on("change", (_, cx) => cx.notify());
    this.filter.on("submit", (_, cx) => {
      const first = this.hosts()[0];
      if (first) this.choose(first, cx);
    });
    this.routes = [];
    this.panel = false;
    this.lines = [];
    if (options.missingRuntime) this.message = "未检测到 WebView2，请在设置中切换到系统浏览器。";
    if (!checking()) this.address.focus();
  }

  hosts() {
    const query = this.filter.value().trim().toLowerCase();
    const entries = this.ssh || machines().filter(entry => entry.name && entry.layout === "ready");
    return entries.map(entry => entry.name).filter(name => name.toLowerCase().includes(query));
  }

  choose(machine, cx) {
    if (this.busy) return;
    this.machine = machine;
    this.toggle(null, cx);
    this.address.focus();
  }

  toggle(section, cx) {
    if (this.busy) return;
    this.refresh?.cancel();
    this.refresh = null;
    this.confirm = null;
    this.lines = [];
    this.message = "";
    this.section = this.section === section ? null : section;
    this.panel = this.section === "routes";
    if (this.panel) return this.request("list", null, cx);
    if (this.section === "machines" && !checking()) {
      this.filter.set_value("");
      this.filter.focus();
      cx.spawn(async cx => {
        try {
          this.ssh = await sshMachines();
        } catch (error) {
          if (this.section === "machines") this.message = String(error.message || error);
        }
        cx.notify();
      });
    }
    cx.notify();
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
    if (mode === "forward" && !url) {
      this.message = "请先输入需要固定转发的回环地址。";
      cx.notify();
      return;
    }
    this.busy = true;
    this.confirm = null;
    this.message = "";
    const overlay = props()?.overlay;
    cx.notify();
    cx.spawn(async cx => {
      try {
        const snapshot = await openPage(this.machine, url, mode);
        if (overlay && mode !== "forward") return closeOverlay(overlay);
        if (this.panel) this.display(snapshot, cx);
        this.message = mode === "forward" ? "已申请固定转发。" : "";
      } catch (error) {
        this.message = String(error.message || error).includes("WEBVIEW2_UNAVAILABLE")
          ? "未检测到 WebView2，请在设置中切换到系统浏览器。" : String(error.message || error);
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
      this.message = `再次点击确认清除${all ? "全部主机" : this.machine || "本机"}的登录状态、历史记录和收藏夹。`;
      cx.notify();
      return;
    }
    this.confirm = null;
    this.busy = true;
    const machine = all ? null : this.machine;
    cx.spawn(async cx => {
      try {
        const count = await clearData(machine, all);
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
    const icon = (name, size = 15) => svg(`mods/workspace-chrome/${name}.svg`).size(size).flex_none();
    const button = (id, label, action, selected = false) => h_flex().id(id).px(9).h(28)
      .items_center().justify_center().gap(6).rounded(7).flex_none().cursor_pointer()
      .bg(selected ? colors.selected : colors.surface)
      .text_color(selected ? colors.foreground : colors.muted)
      .hover(style => style.bg(colors.hover).text_color(colors.foreground))
      .on_click((_, cx) => action(cx)).child(label);
    const tool = (id, name, label) => button(id, icon(name), cx => this.toggle(id, cx), this.section === id)
      .px(0).size(28).accessibility_label(label).tooltip(label);
    const tab = props()?.role === "browser";
    const form = v_flex().w_full().max_w(760).flex_none().gap(12).p(tab ? 20 : 14);
    const muted = text => div().text_size(12).text_color(colors.muted).child(text);
    const mode = browserMode(this.machine);
    const machine = this.machine;
    const title = machine ? `SSH / ${machine}` : "选择 SSH 主机";
    form.child(h_flex().items_center().gap(5)
      .child(button("local", icon("monitor"), cx => this.choose(null, cx), !machine).child("本机"))
      .child(button("machines", icon("server"), cx => this.toggle("machines", cx), Boolean(machine))
        .flex_shrink(1).min_w(0).tooltip(title)
        .child(div().min_w(0).truncate().child(machine ? title : "SSH"))
        .child(icon("chevron-down", 12)))
      .child(div().flex_1())
      .child(tool("routes", "layers", "SSH 隧道"))
      .child(tool("settings", "settings", "浏览器设置")));
    if (this.section === "machines") {
      const hosts = this.hosts();
      const list = v_flex().gap(3).p(5).bg(colors.surface).rounded(9).border_1().border_color(colors.border);
      list.child(div().px(6).py(4).child(Input.new(this.filter).w_full()));
      if (!hosts.length) list.child(muted(this.filter.value() ? "没有匹配的主机" : "在 Herdr 的机器设置中添加 SSH 主机").p(7));
      const choices = v_flex().max_h(170).overflow_y_scrollbar();
      for (const host of hosts) {
        choices.child(h_flex().id(`host-${host}`).h(31).flex_none().px(9).gap(9).items_center().rounded(7)
          .cursor_pointer().hover(style => style.bg(colors.hover)).on_click((_, cx) => this.choose(host, cx))
          .child(icon("server", 14).text_color(colors.muted))
          .child(div().flex_1().truncate().child(host))
          .when(host === machine, row => row.child(icon("check", 14).text_color(colors.accent))));
      }
      form.child(list.child(choices));
    }
    const browser = mode === "open" ? "Porthole" : "系统浏览器";
    form.child(h_flex().items_center().gap(8)
      .child(h_flex().flex_1().min_w(0).h(36).px(10).gap(8).items_center()
        .rounded(9).bg(colors.surface).border_1().border_color(colors.border)
        .child(svg(globe).size(15).flex_none().text_color(colors.muted))
        .child(div().flex_1().min_w(0).child(Input.new(this.address).w_full())))
      .child(h_flex().id("open").h(36).px(16).rounded(9).items_center().flex_none().gap(6)
        .bg(colors.solid).text_color(colors.solid_foreground).cursor_pointer()
        .hover(style => style.opacity(0.88)).tooltip(`用${browser}打开 · Enter`)
        .on_click((_, cx) => this.open(mode, cx))
        .when(Boolean(this.busy), row => row.child(icon("spinner", 14).spin(900)))
        .child("打开")));
    if (this.message) form.child(div().text_size(12).child(this.message));
    if (this.section === "settings") {
      const pick = (scope, label) => h_flex().items_center().gap(5).flex_wrap()
        .child(div().flex_1().min_w(60).child(label))
        .children([["external", "系统默认"], ["open", "Porthole"]].map(([value, name]) =>
          button(`${label}-${value}`, name, cx => {
            setBrowserMode(scope, value);
            this.confirm = null;
            this.message = "";
            cx.notify();
          }, browserMode(scope) === value)
            .when(browserMode(scope) === value, row => row.child(icon("check", 13).text_color(colors.accent)))));
      const keep = shared("porthole.persist") === true;
      form.child(v_flex().border_t_1().border_color(colors.border).pt(10).gap(7)
        .child(pick(null, "本机"))
        .child(pick("ssh", "SSH"))
        .when(browserMode("ssh") === "external", el => el.child(muted("系统浏览器只转发 SSH 回环地址，其他网址由本机直接打开。")))
        .child(h_flex().items_center().gap(5).flex_wrap()
          .child(div().flex_1().min_w(90).child("Porthole 数据"))
          .children([[false, "临时浏览"], [true, "保留登录"]].map(([value, name]) =>
            button(`persist-${value}`, name, cx => {
              setShared("porthole.persist", value);
              this.confirm = null;
              cx.notify();
            }, keep === value)))))
        .child(h_flex().gap(5).flex_wrap()
          .child(button("check", "环境自检", cx => this.check(cx)))
          .child(button("clear-host", machine ? "清除此主机数据" : "清除本机数据", cx => this.clear(false, cx)))
          .child(button("clear-all", "清除全部数据", cx => this.clear(true, cx))));
      for (const line of this.lines) form.child(muted(line));
    }
    if (this.panel) {
      if (machine) form.child(button("forward", "固定转发此地址", cx => this.open("forward", cx)));
      form.child(renderTunnels(this, colors, button));
    }
    return panel.items_center().overflow_y_scrollbar().child(form);
  }
}
