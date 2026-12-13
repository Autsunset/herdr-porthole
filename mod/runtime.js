import { appHome, exec, hc, shared, theme } from "herdr";

function checked(result, fallback) {
  if (result.code !== 0) throw new Error(result.stderr.trim().slice(-500) || fallback);
  return result.stdout.trim();
}

async function machineFor(name) {
  if (!name) throw new Error("请先切换到 Herdr 远程空间");
  const data = checked(await hc(["machine", "ls", "--json"]), "无法读取 Herdr Machines");
  const entries = JSON.parse(data).machines.filter(entry => entry.name === name);
  const machine = entries[0];
  if (entries.length !== 1 || machine.via !== false || machine.temporary ||
      typeof machine.target !== "string" || !machine.target.trim()) {
    throw new Error(`${name} 没有唯一可用的 SSH 目标`);
  }
  return machine;
}

function helper(args) {
  return exec(`${appHome()}/mods/porthole/porthole.exe`, args, { timeout: 5000 });
}

export function graceSeconds() {
  const value = shared("porthole.graceSeconds");
  return Number.isInteger(value) && value >= 0 && value <= 86400 ? value : 30;
}

export async function openPage(machine, url, mode = "open", persist = shared("porthole.persist") === true) {
  const entry = await machineFor(machine);
  const colors = theme();
  const palette = ["chrome", "foreground", "input", "accent", "muted"].map(key => colors[key]).join(",");
  const identity = JSON.stringify([entry.name, entry.id || null]);
  const result = await helper([`herdr-${mode}`, entry.target, url, palette, identity, String(graceSeconds()), persist ? "persistent" : "temporary"]);
  return JSON.parse(checked(result, "无法启动 Porthole"));
}

export async function clearData(machine) {
  const entry = machine ? await machineFor(machine) : null;
  const scope = entry ? [entry.target, JSON.stringify([entry.name, entry.id || null])] : ["all"];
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
