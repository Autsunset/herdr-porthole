import Porthole from "./porthole.js";
import { browserMode, launchMode, setBrowserMode } from "./runtime.js";

export default class PanelCheck extends Porthole {
  init(options, cx) {
    super.init(options, cx);
    const host = "fixture";
    const route = (machine, url, expected) => {
      const actual = launchMode(machine, url, browserMode(machine));
      if (actual !== expected) throw new Error(`${url} should use ${expected}, got ${actual}`);
    };
    route(null, "http://localhost:3000", "system");
    route(host, "http://localhost:3000", "open");
    route(host, "https://example.org", "open");
    setBrowserMode(null, "open");
    route(null, "http://localhost:3000", "local");
    route(host, "http://localhost:3000", "open");
    setBrowserMode(host, "external");
    route(host, "http://127.0.0.1:3000", "external");
    route(host, "[::1]:3000", "external");
    route(host, "https://example.org", "system");
    route(null, "http://localhost:3000", "local");
    this.machine = host;
    this.ssh = [{ name: host }, { name: "second" }];
    this.allRoutes = true;
    this.routes = ["connecting", "ready", "idle", "stopping", "disconnected"].map((state, index) => ({
      id: String(index), machine: host, port: 54000 + index,
      remote: "localhost:3000", created: 10000000, state,
      browser: index === 1, pinned: index === 1, tabs: index === 1 ? 2 : 0,
      error: index === 4 ? "SSH 连接已断开" : null,
    }));
  }

  render(cx) {
    this.panel = false;
    this.section = "machines";
    super.render(cx);
    this.section = "settings";
    super.render(cx);
    this.section = "routes";
    this.panel = true;
    return super.render(cx);
  }
}
