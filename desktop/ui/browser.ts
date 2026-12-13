import { invoke } from "@tauri-apps/api/core";

type Page = { occupied: boolean, id: number, address: string, title: string, back: boolean, forward: boolean, error: string, closing: boolean };
const form = document.querySelector("form")!;
const address = document.querySelector("input")!;
const status = document.querySelector("output")!;
const back = document.querySelector<HTMLButtonElement>("#back")!;
const forward = document.querySelector<HTMLButtonElement>("#forward")!;
const reload = document.querySelector<HTMLButtonElement>("#reload")!;
const tabs = document.querySelector("#tabs")!;
let selected: Page | undefined;

async function act(type: string, id = selected?.id, url?: string) {
  status.value = "";
  try {
    await invoke("page", { action: { type, id, address: url } });
  } catch (error) {
    if (id === selected?.id) status.title = status.value = String(error);
  }
}

back.onclick = () => act("back");
forward.onclick = () => act("forward");
reload.onclick = () => act("reload");
form.onsubmit = event => {
  event.preventDefault();
  if (selected?.occupied) {
    address.value = selected.address;
    return;
  }
  act("navigate", selected?.id, address.value);
};
document.querySelector<HTMLButtonElement>("#new")!.onclick = () => act("new");
document.querySelector<HTMLButtonElement>("#exit")!.onclick = () => invoke("exit");

function addTab(id: number) {
  const tab = document.createElement("div");
  tab.className = "tab";
  const title = document.createElement("button");
  title.className = "title";
  title.onclick = () => act("select", id);
  const close = document.createElement("button");
  close.className = "close";
  close.textContent = "×";
  close.onclick = () => act("close", id);
  tab.append(title, close);
  tabs.append(tab);
  return {tab, title, close};
}

const controls = new Map<number, ReturnType<typeof addTab>>();

window.addEventListener("pages", event => {
  const state = (event as CustomEvent<{pages: Page[], selected: number | null}>).detail;
  const previous = selected;
  selected = state.pages.find(p => p.id === state.selected);
  const occupied = !!selected?.occupied;
  address.readOnly = occupied;
  form.querySelector<HTMLButtonElement>('[type="submit"]')!.disabled = occupied;
  back.disabled = occupied || !selected?.back || selected.closing;
  forward.disabled = occupied || !selected?.forward || selected.closing;
  reload.disabled = occupied || !selected || selected.closing || selected.address === "about:blank";
  const changed = previous?.id !== selected?.id;
  if (changed || selected?.address !== previous?.address) {
    address.value = selected?.address === "about:blank" ? "" : selected?.address ?? "";
    if (!address.value) address.focus();
  }
  status.title = status.value = occupied ? "任务占用中，仅可查看" : selected?.error ? "加载失败 " + selected.error : "";
  const open = new Set(state.pages.map(page => page.id));
  for (const [id, item] of controls) {
    if (!open.has(id)) {
      item.tab.remove();
      controls.delete(id);
    }
  }
  for (const page of state.pages) {
    const item = controls.get(page.id) ?? addTab(page.id);
    controls.set(page.id, item);
    const {tab, title, close} = item;
    tab.classList.toggle("selected", page === selected);
    title.textContent = page.address === "about:blank" ? "新标签页" : page.title || page.address;
    if (page.occupied) title.textContent = "任务 · " + title.textContent;
    title.title = title.textContent;
    title.setAttribute("aria-pressed", String(page === selected));
    close.title = "关闭 " + title.textContent;
    close.setAttribute("aria-label", close.title);
    title.disabled = page.closing;
    close.disabled = page.closing || page.occupied;
    if (page.occupied) close.title = "任务占用中，无法关闭";
  }
  if (changed) tabs.querySelector(".selected")?.scrollIntoView({ inline: "nearest" });
});
