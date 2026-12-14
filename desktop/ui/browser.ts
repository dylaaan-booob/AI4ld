import "./access";
import { invoke } from "@tauri-apps/api/core";

type Page = { popup_blocked: boolean, occupied: boolean, id: number, address: string, title: string, back: boolean, forward: boolean, error: string, closing: boolean };
type Intervention = { id: string, revision: string, step: string, reason: string, page: { id: number }, presented: boolean, review_requested: boolean, feedback: string };
type Download = { id: number, page: number, cancelling: boolean, name: string, received: number, total: number, result: string | null };
const downloads = document.querySelector<HTMLElement>("#downloads")!;
let closingSource: number | undefined;
const transfers = new Map<number, HTMLDivElement>();
function bytes(n: number) {
  if (n < 1024) return n + " B";
  const power = Math.min(3, Math.floor(Math.log2(n) / 10));
  return Number((n / (1024 ** power)).toFixed(1)) + " " + ["B","KiB","MiB","GiB"][power];
}

window.addEventListener("downloads", event => {
  const items = (event as CustomEvent<Download[]>).detail;
  if (closingSource !== undefined && !items.some(item => item.page === closingSource && !item.result)) {
    closingSource = undefined;
    status.value = status.title = "";
  }
  for (const [id,row] of transfers) {
    if (items.every(item => item.id !== id)) {
      transfers.delete(id);
      row.remove();
    }
  }
  for (const item of items) {
    let row = transfers.get(item.id);
    if (!row) {
      row = document.createElement("div");
      row.append(document.createElement("strong"), document.createElement("span"), document.createElement("button"));
      transfers.set(item.id, row);
      downloads.prepend(row);
    }
    const name = row.querySelector("strong")!;
    name.title = name.textContent = item.name;
    const status = row.querySelector("span")!;
    const total = item.total > 0 ? " / " + bytes(item.total) : "";
    status.title = status.textContent = item.result ?? (item.cancelling ? "正在取消…" : "正在下载 · " + bytes(item.received) + total);
    const action = row.querySelector("button")!;
    action.textContent = item.result ? "×" : "取消";
    action.title = (item.result ? "关闭提示 · " : "取消下载 · ") + item.name;
    action.setAttribute("aria-label", action.title);
    action.className = item.result ? "dismiss" : "cancel";
    action.disabled = !item.result && item.cancelling;
    action.onclick = () => act(item.result ? "dismiss_download" : "cancel_download", item.id);
  }
});

const requests = document.querySelector<HTMLElement>("#requests")!;
const form = document.querySelector("form")!;
const address = document.querySelector("input")!;
const status = document.querySelector("output")!;
const back = document.querySelector<HTMLButtonElement>("#back")!;
const forward = document.querySelector<HTMLButtonElement>("#forward")!;
const reload = document.querySelector<HTMLButtonElement>("#reload")!;
const tabs = document.querySelector("#tabs")!;
const labels = { Clear: "清理会话", Quit: "退出浏览器", Reset: "完整重置" };
type End = keyof typeof labels;
type TaskUse = { status: string, pages: number, sites: string[], steps: string[], capacity_denied: boolean };
type Impact = { transfers: Record<string, string | null>, downloads: Record<string, string>, preparations: Record<string,string>, pages: number[], tasks: Record<string, TaskUse>, requests: string[], gets: Record<string, string | null>, services: unknown[] };
const work = document.querySelector("#work")!;
let preview: Impact | undefined;
const header = document.querySelector("header")!;
const prompt = document.querySelector<HTMLElement>("#session")!;
const keep = document.querySelector<HTMLButtonElement>("#keep")!;
const confirmSession = document.querySelector<HTMLButtonElement>("#confirm")!;
let selected: Page | undefined;
let ending = false;

async function act(type: string, id = selected?.id, url?: string) {
  closingSource = undefined;
  status.value = "";
  try {
    await invoke("page", { action: { type, id, address: url } });
  } catch (error) {
    if (type === "close") closingSource = id;
    if (type === "close" || id === selected?.id) status.title = status.value = String(error);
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
  const state = (event as CustomEvent<{pages: Page[], selected: number | null, requests: Intervention[], manual:boolean, ending: End | null}>).detail;
  if (state.ending) {
    ending = true;
    work.replaceChildren();
    prompt.querySelector("strong")!.textContent = "正在" + labels[state.ending];
    prompt.querySelector("span")!.textContent = "等待浏览器操作结束和页面关闭…";
    keep.hidden = confirmSession.hidden = true;
  } else if (ending) {
    ending = false;
    hidePrompt();
    address.value = "";
    address.focus();
  }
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
    if (!address.value && document.querySelector<HTMLElement>("#access-panel")!.hidden) address.focus();
  }
  const manual = state.manual;
  requests.replaceChildren(...state.requests.map(request => {
    const row = document.createElement("div");
    const step = document.createElement("strong");
    step.title = step.textContent = request.step;
    const reason = document.createElement("span");
    reason.title = reason.textContent = request.reason;
    const respond = (action: string) => invoke("page", {action: {type:"respond", request:request.id, revision:request.revision, action}})
      .catch(error => status.title = status.value = String(error));
    const present = document.createElement("button");
    present.className = "present";
    present.disabled = !state.pages.some(p => p.id === request.page.id && !p.closing);
    present.textContent = request.presented ? "返回页面" : "处理";
    present.onclick = () => respond("present");
    row.append(step, reason);
    if (request.feedback) row.append(request.feedback);
    if (!request.presented || request.page.id !== selected?.id) row.append(present);
    if (request.presented) {
      const review = document.createElement("button");
      review.className = "review";
      review.disabled = request.review_requested;
      review.textContent = request.review_requested ? "复核中" : "继续";
      review.onclick = () => respond("review");
      row.append(review);
    }
    const cancel = document.createElement("button");
    cancel.className = "cancel-request";
    cancel.textContent = "取消任务";
    cancel.onclick = () => {
      const original = Array.from(row.childNodes);
      const keep = document.createElement("button");
      keep.textContent = "保留任务";
      keep.onclick = () => row.replaceChildren(...original);
      const confirm = document.createElement("button");
      confirm.className = "cancel-request";
      confirm.textContent = "确认取消";
      confirm.onclick = () => {
        confirm.disabled = true;
        void respond("cancel").finally(() => row.replaceChildren(...original));
      };
      row.replaceChildren(step, "取消将影响所有等待方", keep, confirm);
      keep.focus();
    };
    row.append(cancel);
    return row;
  }));
  status.title = status.value = manual ? "" : occupied ? "任务占用中，仅可查看" : selected?.popup_blocked ? "页面容量不足，请先关闭不用的页面" : selected?.error ? "加载失败 " + selected.error : "";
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

function hidePrompt() {
  preview = undefined;
  prompt.hidden = true;
  header.hidden = requests.inert = false;
}

function endSession(action: End, confirmed?: Impact) {
  if (confirmed) keep.disabled = confirmSession.disabled = true;
  invoke("end_session", { action, confirmed }).catch(error => {
    keep.disabled = confirmSession.disabled = false;
    if (prompt.hidden) status.title = status.value = String(error);
    else prompt.querySelector("span")!.textContent = String(error);
  });
}
document.querySelector<HTMLButtonElement>("#clear")!.onclick = () => endSession("Clear");
document.querySelector<HTMLButtonElement>("#exit")!.onclick = () => endSession("Quit");
document.querySelector<HTMLButtonElement>("#reset")!.onclick = () => endSession("Reset");
keep.onclick = hidePrompt;
window.addEventListener("session", event => {
  const { action, impact, changed } = (event as CustomEvent<{ action: End, impact: Impact, changed: boolean }>).detail;
  const label = labels[action];
  prompt.querySelector("small")!.textContent = action === "Reset"
    ? "退出并删除文献网站数据和认证缓存，保留机构凭据、设置和科研数据"
    : action === "Quit" ? "保留科研数据，网站数据按浏览器规则保存" : "浏览器继续运行，保留网站数据和科研数据";
  const { pages, services, requests: pending } = impact;
  const tasks = Object.keys(impact.tasks).sort();
  const gets = Object.keys(impact.gets).sort();
  const transfers = Object.keys(impact.transfers).sort();
  function row(kind: string, id: string, description: string, added: boolean) {
    const item = document.createElement("li");
    const label = document.createElement("b");
    label.textContent = kind + " " + id.slice(0, 8);
    item.append(label, " ", description);
    if (changed && added) {
      const tag = document.createElement("em");
      tag.textContent = "新增";
      item.append(tag);
    }
    return item;
  }
  const rows = tasks.map(id => {
    const task = impact.tasks[id];
    const parts = [];
    if (task.status !== "Active") parts.push(task.status === "Cancelling" ? "正在取消" : "正在结束");
    if (task.steps.length) parts.push("待介入 · " + task.steps.join("、"));
    if (task.capacity_denied) parts.push("上次申请时页面容量不足");
    if (task.pages) parts.push(task.pages + " 个页面", ...task.sites);
    return row("任务", id, parts.join(" · ") || "尚未使用页面", !preview?.tasks[id]);
  });
  const preparations = Object.entries(impact.preparations);
  for (const [id, service] of preparations) {
    rows.push(row("准备", id, "服务 " + service.slice(0, 8), !preview?.preparations[id]));
  }
  for (const id of transfers) {
    rows.push(row("正文", id, impact.transfers[id] ?? "正在下载", !(id in (preview?.transfers ?? {}))));
  }
  for (const id of gets) {
    rows.push(row("GET", id, impact.gets[id] ?? "正在请求", !(id in (preview?.gets ?? {}))));
  }
  const pendingDownloads = Object.entries(impact.downloads);
  for (const [id, name] of pendingDownloads) {
    rows.push(row("下载", id, name, !(id in (preview?.downloads ?? {}))));
  }
  work.replaceChildren(...rows);
  preview = impact;
  const summary = [`将关闭 ${pages.length} 个页面` + (services.length ? `（含 ${services.length} 个服务页）` : "")];
  if (tasks.length) summary.push(`${tasks.length} 项任务` + (pending.length ? `（${pending.length} 项待介入）` : ""));
  if (preparations.length) summary.push(`${preparations.length} 项服务准备`);
  if (pendingDownloads.length) summary.push(`${pendingDownloads.length} 项下载`);
  if (transfers.length) summary.push(`${transfers.length} 项正文下载`);
  if (gets.length) summary.push(`${gets.length} 项 GET`);
  prompt.querySelector("strong")!.textContent = changed ? "占用已变化" : label + "？";
  prompt.querySelector("span")!.textContent = summary.join(" · ");
  header.hidden = requests.inert = true;
  keep.disabled = confirmSession.disabled = false;
  prompt.hidden = keep.hidden = confirmSession.hidden = false;
  confirmSession.textContent = pendingDownloads.length || tasks.length || gets.length || transfers.length || preparations.length ? "一并取消，" + label : label;
  confirmSession.onclick = () => endSession(action, impact);
  keep.focus();
  work.querySelector("em")?.scrollIntoView({ block: "nearest" });
});

invoke("sync_pages").catch(error => status.title = status.value = String(error));

// CEF sits above the webview. Include wrapped confirmation text and pending rows.
new ResizeObserver(() => {
  const height = Math.ceil(document.body.getBoundingClientRect().height);
  invoke("resize_page", { height }).catch(error => status.title = status.value = String(error));
}).observe(document.body);
