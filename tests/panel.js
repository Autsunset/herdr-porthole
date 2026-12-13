import Porthole from "./porthole.js";
import { remoteWeb } from "./link.js";

for (const address of [
  "http://localhost:3000", "https://[::1]:5173/", "http://127.0.0.1/",
  "http://192.168.1.100:8000", "http://internal.example.test/中文?value=1#demo",
  "http://[fd01::abcd]:8000/", "https://10.0.0.1", "http://api.internal",
  "http://172.16.0.1", "https://172.31.255.255:443",
]) {
  if (!remoteWeb(address)) throw new Error(`Missing remote handler: ${address}`);
}
for (const address of [
  "http://172.15.0.1", "http://172.32.0.1", "https://192.169.1.1",
  "http://localhost.example.org", "https://192.168.0.4.example.org",
  "http://192.168.2.300/", "https://localhost@public.example.org/",
  "https://example.test.example.org/", "file:///tmp/test.png", "https://example.org",
]) {
  if (remoteWeb(address)) throw new Error(`Unexpected remote handler: ${address}`);
}

export default class PanelCheck extends Porthole {
  init(options, cx) {
    super.init(options, cx);
    this.panel = true;
    this.allRoutes = true;
    this.routes = ["connecting", "ready", "idle", "stopping", "disconnected"].map((state, index) => ({
      id: String(index), machine: "fixture", port: 54000 + index,
      remote: "localhost:3000", created: 10000000, state,
      browser: index === 1, pinned: index === 1, tabs: index === 1 ? 2 : 0,
      error: index === 4 ? "SSH 连接已断开" : null,
    }));
  }
}
