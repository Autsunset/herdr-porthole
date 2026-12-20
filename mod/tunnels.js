import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { setShared } from "herdr";
import { graceSeconds } from "./runtime.js";

const status = {
  connecting: "连接中", ready: "已连接", stopping: "关闭中",
  idle: "待回收", disconnected: "已断开",
};

function clock(value) {
  const stamp = new Date(value);
  return [stamp.getHours(), stamp.getMinutes(), stamp.getSeconds()]
    .map(part => String(part).padStart(2, "0")).join(":");
}

function row(view, item, colors, button) {
  const label = (text, ink = colors.muted) => div().text_color(ink).text_size(12).child(text);
  const title = item.browser ? "SOCKS5" : "TCP";
  const actions = h_flex().flex_wrap().items_center().gap(4);
  const action = (verb, text, run) => actions.child(button(`${verb}-${item.id}`, text, run));
  const copy = (value, cx) => {
    cx.write_to_clipboard(value);
    view.message = "已复制。";
    cx.notify();
  };
  if (item.state === "ready" || item.state === "idle") {
    action("copy", "复制原址", cx => copy(item.url, cx));
    action("local", item.browser ? "复制代理" : "复制本地地址", cx => copy(item.local, cx));
    action("show", "打开", cx => view.request("show", item.id, cx));
  }
  if (!["disconnected", "stopping"].includes(item.state)) {
    action("pin", item.pinned ? "取消固定" : "固定", cx =>
      view.request(item.pinned ? "unpin" : "pin", item.id, cx));
    action("stop", view.confirm === item.id ? "确认停止" : "停止", cx => {
      if (!item.refs || view.confirm === item.id) return view.request("stop", item.id, cx);
      view.confirm = item.id;
      cx.notify();
    });
  }
  const summary = h_flex().flex_wrap().gap(9).items_center()
    .child(label(item.machine, colors.foreground))
    .child(label(`${title}  ${item.port || "…"}  →  ${item.remote}`, colors.foreground))
    .child(label(status[item.state] || item.state, item.state === "ready" ? colors.done : colors.muted))
    .child(label(item.pinned ? "已固定" : item.state === "idle" ? "延迟释放" : `${item.tabs} 个标签`))
    .child(label(`创建于 ${clock(item.created)}`));
  const result = v_flex().gap(7).py(8).border_t_1().border_color(colors.border).child(summary);
  if (item.error) result.child(label(item.error, colors.blocked));
  return result.child(actions);
}

export function renderTunnels(view, colors, button) {
  const all = !view.machine || view.allRoutes;
  const visible = view.routes.filter(item => all || item.machine === view.machine);
  const toggle = (value, cx) => { view.allRoutes = value; view.confirm = null; cx.notify(); };
  const controls = h_flex().items_center().flex_wrap().gap(5)
    .when(Boolean(view.machine), el => el.child(button("this-host", "当前主机", cx => toggle(false, cx), !all)))
    .child(button("all-hosts", "全部主机", cx => toggle(true, cx), all))
    .child(button("refresh-routes", "刷新", cx => view.request("list", null, cx)));
  if (view.routes.some(item => item.state !== "disconnected")) {
    controls.child(button("stop-all", view.confirm === "all" ? "确认停止所有主机" : "停止全部", cx => {
      if (view.confirm === "all") return view.request("stop-all", null, cx);
      view.confirm = "all";
      cx.notify();
    }));
  }
  const seconds = graceSeconds();
  const panel = v_flex().gap(7).child(controls);
  if (!visible.length) panel.child(div().py(10).text_color(colors.muted).child(view.busy ? "正在读取…" : "暂无 Porthole 转发"));
  for (const item of visible) panel.child(row(view, item, colors, button));
  return panel.child(h_flex().gap(5).items_center().flex_wrap()
    .child(div().text_size(12).text_color(colors.muted).child("新转发空闲回收"))
    .children([0, 15, 30, 60, 120].map(value => button(`grace-${value}`, value ? `${value}s` : "立即",
      cx => { setShared("porthole.graceSeconds", value); cx.notify(); }, value === seconds))));
}
