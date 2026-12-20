import { openOverlay, run } from "herdr";
import { openPage, preview } from "./runtime.js";
import { randomUUID } from "crypto";

export async function handleLink({ link, source }) {
  if (link.kind === "file") {
    if (!source.machine) return "pass";
    if (!source.pane && !source.space) throw new Error("请在远程空间内预览文件");
    const { ticket } = await preview("prepare", randomUUID().replace(/-/g, ""), source.machine, source.cwd || "", link.raw);
    const props = { ticket, sourceLabel: `${source.machine} · ${link.raw}` };
    if (source.pane) run("pane.split", { pane: source.pane, direction: "right", mod: "porthole", props });
    else run("tab.new", { space: source.space, name: "文件预览", mod: "porthole", props });
    return "handled";
  }
  if (link.kind !== "url" || !/^https?:\/\//i.test(link.url)) return "pass";
  try {
    await openPage(source.machine, link.url);
  } catch (error) {
    if (!String(error.message || error).includes("WEBVIEW2_UNAVAILABLE")) throw error;
    openOverlay({ mod: "porthole", kind: "dialog", width: 530, height: 320,
      props: { machine: source.machine, url: link.url, missingRuntime: true } });
  }
  return "handled";
}
