import { appHome, exec, hc, setShared, shared, theme } from "herdr";

function checked(result, fallback) {
  if (result.code !== 0) throw new Error(result.stderr.trim().slice(-500) || fallback);
  return result.stdout.trim();
}

export async function sshMachines() {
  const data = checked(await hc(["machine", "ls", "--json"]), "无法读取 Herdr Machines");
  return JSON.parse(data).machines.filter(entry => entry.name && entry.via === false && !entry.temporary &&
    typeof entry.target === "string" && entry.target.trim());
}

async function machineFor(name) {
  const entries = (await sshMachines()).filter(entry => entry.name === name);
  if (entries.length !== 1) {
    throw new Error(`${name} 没有唯一可用的 SSH 目标`);
  }
  return entries[0];
}

function helper(args) {
  return exec(`${appHome()}/mods/porthole/porthole.exe`, args, { timeout: 5000 });
}

export function graceSeconds() {
  const value = shared("porthole.graceSeconds");
  return Number.isInteger(value) && value >= 0 && value <= 86400 ? value : 30;
}

const browserKey = machine => machine ? "porthole.browser.ssh" : "porthole.browser.local";

export function browserMode(machine) {
  const saved = shared(browserKey(machine));
  return saved === "external" || saved === "open" ? saved : machine ? "open" : "external";
}

export function setBrowserMode(machine, mode) {
  setShared(browserKey(machine), mode);
}

export function launchMode(machine, url, mode) {
  if (mode === "forward") {
    if (!machine) throw new Error("请先选择 SSH 主机");
    return "forward";
  }
  if (mode === "open") return machine ? "open" : "local";
  const loopback = /^(?:https?:\/\/)?(?:localhost|127\.0\.0\.1|\[::1\])(?::[0-9]+)?(?:[/?#]|$)/i;
  return machine && loopback.test(url) ? "external" : "system";
}

export async function openPage(machine, url, mode = browserMode(machine), persist = shared("porthole.persist") === true) {
  const action = launchMode(machine, url, mode);
  const remote = action !== "local" && action !== "system";
  const entry = remote ? await machineFor(machine) : null;
  const colors = theme();
  const palette = ["chrome", "foreground", "input", "accent", "muted"].map(key => colors[key]).join(",");
  const identity = JSON.stringify([entry?.name || "本机", entry?.id || null]);
  const result = await helper([`herdr-${action}`, entry?.target || "", url, palette, identity, String(graceSeconds()), persist ? "persistent" : "temporary"]);
  return JSON.parse(checked(result, "无法启动 Porthole"));
}

export async function clearData(machine, all) {
  const entry = !all && machine ? await machineFor(machine) : null;
  const scope = entry ? [entry.target, JSON.stringify([entry.name, entry.id || null])] : [all ? "all" : "local"];
  const result = await exec(`${appHome()}/mods/porthole/porthole.exe`, ["clear-data", ...scope, "confirm"], { timeout: 60000 });
  return checked(result, "清除失败，请先关闭对应的浏览器窗口");
}

export async function tunnels(action = "list", id) {
  const result = await helper(["herdr-tunnels", action, ...(id ? [id] : [])]);
  return JSON.parse(checked(result, "无法读取 Porthole 转发"));
}

export async function preview(...args) {
  const result = await exec(`${appHome()}/mods/porthole/porthole.exe`, ["preview", ...args], { timeout: 26500 });
  return JSON.parse(checked(result, "预览失败"));
}

export async function diagnose(machine) {
  const tests = [
    ["WebView2", helper(["doctor"]).then(result => checked(result, "不可用").replace(/^WebView2 /, ""))],
    ["OpenSSH", exec("ssh.exe", ["-V"], {timeout: 4000}).then(result => {
      checked(result, "未安装");
      return (result.stderr || result.stdout).split(",")[0].trim();
    })],
    ["文件预览", preview("check").then(info => `${info.engine} · ${info.core}`)],
  ];
  if (machine) tests.push(["SSH 目标", machineFor(machine).then(entry => entry.target)]);
  const results = await Promise.allSettled(tests.map(test => test[1]));
  return results.map((entry, index) => `${tests[index][0]} · ${entry.status === "fulfilled"
    ? entry.value : String(entry.reason.message || entry.reason).slice(0, 110)}`);
}
