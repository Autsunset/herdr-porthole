import { openOverlay, run } from "herdr";
import { openPage, preview } from "./runtime.js";
import { randomUUID } from "crypto";

export function remoteWeb(url) {
  const match = /^https?:\/\/(\[[0-9a-f:]+\]|[a-z0-9._-]+)(?::[0-9]+)?(?:[/?#]|$)/i.exec(url);
  if (!match) return false;
  const host = match[1].toLowerCase();
  if (["localhost", "127.0.0.1", "[::1]"].includes(host)) return true;
  if (/^\[f[cd][0-9a-f]{2}:[0-9a-f:]+\]$/.test(host)) return true;
  if (/^(?:[a-z0-9_-]+\.)+(?:test|internal)$/.test(host)) return true;
  const parts = host.split(".");
  if (parts.length !== 4 || !parts.every(part => /^(0|[1-9][0-9]{0,2})$/.test(part) && Number(part) < 256)) return false;
  const [first, second] = parts.map(Number);
  return first === 10 || first === 172 && second >= 16 && second <= 31 || first === 192 && second === 168;
}

export async function handleLink({ link, source }) {
  if (!source.machine) return "pass";
  if (link.kind === "file") {
    if (!source.pane && !source.space) throw new Error("请在远程空间内预览文件");
    const { ticket } = await preview("prepare", randomUUID().replace(/-/g, ""), source.machine, source.cwd || "", link.raw);
    const props = { ticket, sourceLabel: `${source.machine} · ${link.raw}` };
    if (source.pane) run("pane.split", { pane: source.pane, direction: "right", mod: "porthole", props });
    else run("tab.new", { space: source.space, name: "文件预览", mod: "porthole", props });
    return "handled";
  }
  if (link.kind !== "url") return "pass";
  if (!remoteWeb(link.url)) return "pass";
  try {
    await openPage(source.machine, link.url);
  } catch (error) {
    if (!String(error.message || error).includes("WEBVIEW2_UNAVAILABLE")) throw error;
    openOverlay({ mod: "porthole", kind: "dialog", width: 530, height: 320,
      props: { machine: source.machine, url: link.url, missingRuntime: true } });
  }
  return "handled";
}
