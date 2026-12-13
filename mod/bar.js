import { panes, run } from "herdr";

export const globe = "mods/porthole/globe.svg";

export function browserTab(space, allPanes) {
  if (!space) return null;
  return space.tabs.find(tab => tab.name === "浏览器" &&
    allPanes.some(pane => pane.tab === tab.id && pane.mod === "porthole"));
}

export function showBrowser(space) {
  if (!space) return run("mod.open", { name: "porthole" });
  const current = browserTab(space, panes());
  if (current) return run("tab.select", { id: current.id });
  return run("tab.new", {
    space: space.id, name: "浏览器", mod: "porthole",
    props: { role: "browser", machine: space.machine || null },
  });
}
