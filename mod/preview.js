import { div, image, uniform_list } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { appHome, readTextFile, theme } from "herdr";
import { randomUUID } from "crypto";
import { preview } from "./runtime.js";

function rows(text) {
  const result = [];
  let start = 0;
  while (start < text.length && result.length < 20000) {
    let end = Math.min(start + 2048, text.length);
    const breakAt = text.slice(start, end).indexOf("\n");
    if (breakAt !== -1) end = start + breakAt;
    result.push(text.slice(start, end).replace(/\r$/, ""));
    start = end + (breakAt === -1 ? 0 : 1);
  }
  if (start < text.length) result.push("… 已达到 20,000 行显示上限");
  return result;
}

export class Preview {
  constructor({ ticket, sourceLabel }) {
    this.ticket = ticket;
    this.label = sourceLabel;
    this.zoom = 1;
    this.offset = { x: 0, y: 0 };
  }

  async cancel() {
    const job = this.job;
    this.job = null;
    if (job) await preview("cancel", job).catch(() => {});
  }

  load(cx, number) {
    if (this.job) return;
    const job = this.job = randomUUID().replace(/-/g, "");
    this.error = "";
    cx.notify();
    cx.spawn(async cx => {
      try {
        const info = await preview("load", this.ticket, job, String(number));
        if (this.job !== job) return;
        if (!/^cache\/porthole\/v2\/[a-f0-9]{64}\.(?:txt|png|jpg|gif|webp|svg)$/.test(info.asset)) {
          throw new Error("缓存路径无效");
        }
        let text;
        if (info.kind === "text") {
          text = await readTextFile(`${appHome()}/${info.asset}`);
          if (text == null) throw new Error("缓存已回收，请刷新");
        }
        if (this.job !== job) return;
        this.info = info;
        this.text = text;
        this.lines = text == null ? null : rows(text);
        this.zoom = 1;
        this.offset = { x: 0, y: 0 };
      } catch (error) {
        if (this.job === job) this.error = String(error.message || error);
      } finally {
        if (this.job === job) {
          this.job = null;
          cx.notify();
        }
      }
    });
  }

  scale(cx, amount) {
    this.zoom = amount ? Math.min(8, Math.max(0.1, this.zoom * amount)) : 1;
    if (!amount) this.offset = { x: 0, y: 0 };
    cx.notify();
  }

  picture() {
    const size = this.size || { width: 1, height: 1 };
    const fit = Math.min(1, size.width / this.info.width, size.height / this.info.height);
    const width = this.info.width * fit * this.zoom;
    const height = this.info.height * fit * this.zoom;
    const place = (space, extent, offset) =>
      Math.max(-extent + 16, Math.min(space - 16, (space - extent) / 2 + offset));
    return div().id("preview-pixels").relative().flex_1().min_h(0).overflow_hidden()
      .on_size_change((next, cx) => { this.size = next; cx.notify(); })
      .on_scroll_wheel((event, cx) => {
        cx.stop_propagation();
        this.scale(cx, Math.exp(event.delta.y / 400));
      })
      .on_pinch((event, cx) => this.scale(cx, 1 + event.delta))
      .on_mouse_down("left", (event, cx) => {
        if (event.click_count === 2) this.scale(cx, 0);
        else this.drag = { start: event.position, base: this.offset };
      })
      .on_window_mouse_up("left", () => { this.drag = null; })
      .on_window_mouse_move((event, cx) => {
        if (!this.drag || event.pressed_button !== "left") return;
        const { start, base } = this.drag;
        this.offset = { x: base.x + event.position.x - start.x, y: base.y + event.position.y - start.y };
        cx.notify();
      })
      .child(image(this.info.asset).absolute().w(width).h(height)
        .left(place(size.width, width, this.offset.x)).top(place(size.height, height, this.offset.y)));
  }

  render() {
    const colors = theme();
    const info = this.info;
    const view = v_flex().size_full().p(8).gap(7).bg(colors.canvas).text_color(colors.foreground).text_size(13);
    const toolbar = h_flex().gap(5).items_center().flex_wrap();
    const button = (label, run) => toolbar.child(div().id(`preview-${label}`).px(7).py(4)
      .bg(colors.surface).hover(style => style.bg(colors.hover)).on_click((_, cx) => run(cx)).child(label));
    if (this.job) {
      button("取消", cx => { this.cancel(); this.error = "已取消"; cx.notify(); });
    } else {
      button("刷新", cx => this.load(cx, info?.page || 1));
    }
    if (info?.kind === "image") {
      button("−", cx => this.scale(cx, 0.8));
      button(`${Math.round(this.zoom * 100)}% · 适应`, cx => this.scale(cx, 0));
      button("＋", cx => this.scale(cx, 1.25));
      if (info.pages > 1) {
        if (info.page > 1) button("上页", cx => this.load(cx, info.page - 1));
        toolbar.child(div().child(`${info.page} / ${info.pages}`));
        if (info.page < info.pages) button("下页", cx => this.load(cx, info.page + 1));
      }
      toolbar.child(div().text_color(colors.muted).child(`${info.width} × ${info.height}`));
    }
    if (this.lines) button("复制文本", cx => cx.write_to_clipboard(this.text));
    view.child(div().truncate().text_color(colors.muted).child(this.label || "文件预览")).child(toolbar);
    const message = this.job ? "正在读取远程文件…" : this.error || info?.notice;
    if (message) view.child(div().text_color(colors.muted).child(message));
    if (this.lines) {
      const lines = this.lines;
      view.child(uniform_list("preview-lines", lines.length, index => String(index), range => {
        const items = [];
        for (let index = range.start; index < range.end; index++) {
          items.push(h_flex().h(21).gap(10).items_center()
            .child(div().w(52).flex_none().text_color(colors.dim).child(String(index + 1)))
            .child(div().truncate().tooltip(lines[index]).child(lines[index])));
        }
        return items;
      }).flex_1().min_h(0).w_full());
    } else if (info) view.child(this.picture());
    return view;
  }
}
