import { invoke } from "@tauri-apps/api/core";
import "./access.css";

type School = { name: string, name_en: string, idp_entity_id: string };
type Product = { production: string, product_name: string, url: string, wayfless_url_template: string | null, unavailable_reason: string | null };
const fields = {
  product_tenant_id: "产品 tenant ID",
  gale_location_id: "Gale location ID",
  institution_resource_url: "机构资源 URL",
};
type Field = keyof typeof fields;
type Carsi = { kind: "carsi", production: string } & Partial<Record<Field, string | null>>;
type Service = { id: string, revision: string, entry: Carsi | { kind: "direct", url: string } };
type Source = {kind: "journal", issns: string[], source_id: string | null} | {kind: "conference", source_id: string};
type Mapping = {service_id: string, revision: string, source: Source};
type RecordAccess = {version: Record<string,string>, source_id: string | null, issns: string[], service_ids: string[]};
type Settings = { mappings: Mapping[], idp_entity_id: string | null, institution_revision: string, services: Service[] };

const element = (id: string) => document.getElementById(id)!;
const input = (id: string) => element(id) as HTMLInputElement;
const button = (id: string) => element(id) as HTMLButtonElement;
const select = (id: string) => element(id) as HTMLSelectElement;
const panel = element("access-panel");
const error = element("access-error");
const overview = element("access-overview");
const schoolEditor = element("school-editor");
const serviceEditor = element("service-editor");
const mappingEditor = element("mapping-editor");
const results = element("paper-services");
const list = element("service-list");
const kind = select("entry-kind");
const parameter = input("parameter");
let schools: School[], products: Product[], settings: Settings;
let editing: Service | undefined;
let busy = false;

function show(view: HTMLElement) {
  error.textContent = "";
  for (const part of [overview, schoolEditor, serviceEditor, mappingEditor]) part.hidden = part !== view;
  panel.scrollTop = 0;
}

async function load(change: object | null = null) {
  if (busy) return;
  busy = true;
  panel.inert = true;
  try {
    if (!schools) [schools, products] = await invoke<[School[], Product[]]>("access_catalog");
    settings = await invoke<Settings>("access_settings", { change });
    render();
  } catch (reason) {
    error.textContent = String(reason);
    panel.scrollTop = 0;
  } finally {
    panel.inert = busy = false;
  }
}

function toggle() {
  if (busy) return;
  panel.hidden = !panel.hidden;
  button("access").setAttribute("aria-expanded", String(!panel.hidden));
  if (!panel.hidden) {
    overview.hidden = schoolEditor.hidden = mappingEditor.hidden = serviceEditor.hidden = true;
    void load();
  }
}
window.addEventListener("service-presented", () => {
  panel.hidden = true;
  button("access").setAttribute("aria-expanded", "false");
});
button("access").onclick = toggle;
button("close-access").onclick = toggle;
button("refresh-access").onclick = () => load();
document.querySelectorAll<HTMLButtonElement>(".cancel-access").forEach(b => b.onclick = () => render());

function action(className: string, text: string, click: () => void) {
  const b = document.createElement("button");
  b.className = className;
  b.textContent = text;
  b.onclick = click;
  return b;
}

function render() {
  const school = schools.find(s => s.idp_entity_id === settings.idp_entity_id);
  element("school-name").textContent = school ? school.name + " · " + school.name_en : "尚未选择机构";
  element("school-id").textContent = school?.idp_entity_id ?? "";
  button("choose-school").textContent = school ? "更换机构" : "选择机构";
  list.replaceChildren(...settings.services.map(service => {
    const { entry, id, revision } = service;
    const row = document.createElement("div");
    row.className = "row";
    const summary = document.createElement("div");
    summary.className = "summary";
    const name = document.createElement("strong");
    const detail = document.createElement("div");
    const product = entry.kind === "carsi" ? products.find(p => p.production === entry.production) : null;
    name.textContent = entry.kind === "direct" ? entry.url : entry.production;
    detail.textContent = (product ? "CARSI · " + (product.unavailable_reason ?? product.product_name) : "Direct") + " · " + id.slice(0, 8);
    summary.title = id;
    summary.append(name, detail);
    const edit = action("edit-service", "修改", () => editService(service));
    const remove = action("remove-service danger", "移除", () => {
      const linked = settings.mappings.filter(m => m.service_id === id);
      if (linked.length) detail.textContent = "一并解除 " + linked.map(m => sourceName(m.source)).join("、");
      row.replaceChildren(summary, action("cancel-access", "取消", render),
        action("delete-service danger", "确认移除", () => load({ action: "remove", id, revision,
          unlink: linked.map(m => m.revision) })));
    });
    row.append(summary);
    if (entry.kind === "direct") serviceControls(service, summary, row);
    row.append(edit, remove);
    return row;
  }));
  results.replaceChildren();
  button("new-mapping").disabled = !settings.services.length;
  element("mapping-list").replaceChildren(...settings.mappings.map(mapping => {
    const row = document.createElement("div");
    row.className = "row";
    row.append(summary(sourceName(mapping.source), [serviceName(mapping.service_id)]),
      action("edit-mapping", "修改", () => editMapping(mapping)),
      action("unmap danger", "解除", () => load({action: "unmap", revision: mapping.revision})));
    return row;
  }));
  show(overview);
}

function filter<T>(search: HTMLInputElement, box: HTMLSelectElement, items: T[],
                   label: (item: T) => string, value: (item: T) => string,
                   selected: string | null, update: () => void) {
  function populate() {
    const q = search.value.trim().toLowerCase();
    const options = items.filter(item => (label(item) + " " + value(item)).toLowerCase().includes(q))
      .map(item => new Option(label(item), value(item)));
    box.replaceChildren(...options);
    box.selectedIndex = options.length ? 0 : -1;
    if (!q && selected) box.value = selected;
    update();
  }
  box.onchange = update;
  search.value = "";
  search.oninput = populate;
  populate();
  search.focus();
}

button("choose-school").onclick = () => {
  show(schoolEditor);
  const box = select("schools");
  button("clear-school").hidden = element("school-impact").hidden = !settings.idp_entity_id;
  filter(input("school-search"), box, schools, s => s.name + " · " + s.name_en,
    s => s.idp_entity_id, settings.idp_entity_id, () => {
      element("school-details").textContent = box.value || "未找到机构";
      button("save-school").disabled = !box.value || box.value === settings.idp_entity_id;
    });
};
function setSchool(id: string | null) {
  void load({ action: "institution", revision: settings.institution_revision, idp_entity_id: id });
}
button("save-school").onclick = () => setSchool(select("schools").value);
button("clear-school").onclick = () => setSchool(null);

function editService(current?: Service) {
  editing = current;
  const entry = current?.entry;
  show(serviceEditor);
  element("service-heading").textContent = current ? "修改服务" : "添加服务";
  kind.value = entry?.kind ?? "carsi";
  input("direct-url").value = entry?.kind === "direct" ? entry.url : "";
  filter(input("product-search"), select("products"), products,
    p => p.production === p.product_name ? p.production : p.production + " · " + p.product_name,
    p => p.production, entry?.kind === "carsi" ? entry.production : null, () => {
      const product = products.find(p => p.production === select("products").value);
      const field = (Object.keys(fields) as Field[]).find(f => product?.wayfless_url_template?.includes("{" + f + "}"));
      const route = product?.unavailable_reason ?? (product?.wayfless_url_template ? "WAYFless" : "Portal");
      element("product-details").textContent = product ? product.production + " · " + route + " · " + product.url : "未找到产品";
      element("parameter-field").hidden = !field;
      parameter.name = field ?? "";
      parameter.value = field && entry?.kind === "carsi" && entry.production === product?.production ? entry[field] ?? "" : "";
      parameter.disabled = !settings.idp_entity_id;
      if (field) {
        element("parameter-field").querySelector("span")!.textContent = fields[field] + "（可选）";
        parameter.placeholder = settings.idp_entity_id ? "留空时从 Portal 进入" : "选择机构后可填写，留空时从 Portal 进入";
      }
      displayKind();
    });
  if (kind.value === "direct") input("direct-url").focus();
}
function displayKind() {
  const direct = kind.value === "direct";
  element("direct-field").hidden = !direct;
  element("carsi-fields").hidden = direct;
  button("save-service").disabled = !direct && !select("products").value;
}
kind.onchange = displayKind;
button("new-service").onclick = () => editService();
button("save-service").onclick = () => {
  const entry = kind.value === "direct"
    ? { kind: "direct", url: input("direct-url").value }
    : { kind: "carsi", production: select("products").value,
        ...(parameter.name && parameter.value.trim() ? { [parameter.name]: parameter.value.trim() } : {}) };
  const change = editing ? { action: "update", id: editing.id, revision: editing.revision } : { action: "add" };
  void load({ ...change, entry, institution_revision: settings.institution_revision });
};

type ServiceStatus = {
  latest: { id:string, settled:boolean, outcome: string, error?: string } | null,
  prepared: boolean,
  page: { original_document: boolean, occupied: boolean, closing: boolean, error?: string } | null
};

function serviceControls(service: Service, summary: HTMLElement, row: HTMLElement) {
  const state = document.createElement("div");
  state.setAttribute("role", "status");
  summary.append(state);
  const prepare = action("prepare-service", "准备", () => run("submit"));
  let attempt: string | undefined;
  const cancel = action("cancel-prepare danger", "取消准备", () => run("cancel"));
  cancel.hidden = true;
  const open = action("open-service primary", "打开", () => run("open"));
  row.append(open, prepare, cancel);
  let timer: number | undefined;
  let version = 0;
  async function run(action: "open" | "submit" | "status" | "cancel") {
    const current = ++version;
    window.clearTimeout(timer);
    if (action !== "status") {
      open.disabled = prepare.disabled = cancel.disabled = true;
      state.textContent = action === "cancel" ? "正在请求取消…" : "正在准备…";
    }
    try {
      const request = { id: action === "cancel" ? attempt : service.id, revision: service.revision, action };
      const { latest, prepared, page } = await invoke<ServiceStatus>("access_service", { request });
      if (current !== version) return;
      attempt = latest?.id;
      const parts: string[] = [];
      if (latest) parts.push(latest.id.slice(0,8));
      if (latest?.outcome === "Unconfirmed") parts.push("无法确认准备结局，请检查会话");
      if (latest?.outcome === "Queued") parts.push("排队中");
      if (latest?.outcome === "Preparing") parts.push("正在准备…");
      if (latest?.outcome === "Cancelling") parts.push("正在取消…");
      if (latest?.outcome === "Cancelled") parts.push("已取消");
      if (latest?.outcome === "TimingOut") parts.push("已超时，正在关闭…");
      if (latest?.outcome === "TimedOut") parts.push("准备超时");
      if (latest?.outcome === "Failed") parts.push("最近准备失败 · " + latest.error);
      if (latest?.outcome === "Opened") parts.push("目标已打开");
      parts.push(prepared ? "本会话已准备" : "尚未准备");
      if (page) {
        parts.push(page.closing ? "正在关闭" : page.original_document ? "保留原文档" : "文档已变化");
        if (page.occupied) parts.push("占用中，仅可查看");
        if (page.error) parts.push(page.error);
      } else if (prepared) parts.push("服务页已关闭");
      state.textContent = parts.join(" · ");
      const active = !!latest && !latest.settled;
      prepare.disabled = !!page?.occupied || !!page?.closing || active;
      open.disabled = active && !page;
      cancel.hidden = !active;
      cancel.disabled = latest?.outcome !== "Queued" && latest?.outcome !== "Preparing";
      if (active && latest?.outcome !== "Unconfirmed") {
        timer = window.setTimeout(() => { if (row.isConnected && !panel.hidden) void run("status"); }, 500);
      }
    } catch (reason) {
      if (current !== version) return;
      state.textContent = String(reason);
      open.disabled = prepare.disabled = false;
      cancel.hidden = true;
    }
  }
  row.addEventListener("refresh-progress", () => void run("status"));
  void run("status");
}

window.addEventListener("preparation", () => {
  if (!panel.hidden && !overview.hidden) {
    for (const row of Array.from(list.children)) row.dispatchEvent(new Event("refresh-progress"));
  }
});

function summary(title: string, details: string[]) {
  const box = document.createElement("div");
  box.className = "summary";
  const name = document.createElement("strong");
  name.textContent = title;
  box.append(name);
  for (const text of details) {
    const detail = document.createElement("div");
    detail.textContent = text;
    box.append(detail);
  }
  return box;
}

function sourceName(source: Source) {
  return source.kind === "conference" ? "会议 · " + source.source_id :
    [...source.issns, source.source_id].filter(Boolean).join(" · ");
}

function serviceName(id: string) {
  const entry = settings.services.find(service => service.id === id)?.entry;
  if (!entry) return id;
  return (entry.kind === "carsi" ? entry.production : entry.url) + " · " + id.slice(0, 8);
}

function editMapping(current?: Mapping) {
  const type = select("mapping-kind");
  const issn = input("mapping-issn");
  const id = input("mapping-id");
  const services = select("mapping-service");
  show(mappingEditor);
  type.value = current?.source.kind ?? "journal";
  issn.value = current?.source.kind === "journal" ? current.source.issns[0] : "";
  id.value = current?.source.source_id ?? "";
  type.disabled = issn.disabled = id.disabled = Boolean(current);
  services.replaceChildren(...settings.services.map(s => new Option(serviceName(s.id), s.id)));
  if (current) services.value = current.service_id;
  function update() {
    const journal = type.value === "journal";
    element("mapping-number").hidden = !journal;
    element("mapping-id-label").textContent = journal ? "OpenAlex Source ID（同号期刊必填）" : "会议 OpenAlex Source ID";
    button("save-mapping").disabled = !(journal ? issn : id).value.trim() || !services.value;
  }
  type.onchange = issn.oninput = id.oninput = update;
  update();
  (current ? services : issn).focus();
  button("save-mapping").onclick = () => {
    const target = type.value === "journal"
      ? {kind: "journal", issn: issn.value, source_id: id.value.trim() || null}
      : {kind: "conference", source_id: id.value};
    void load({action: "map", service_id: services.value, target, revision: current?.revision});
  };
}
button("new-mapping").onclick = () => editMapping();

const paper = input("lookup-paper");
paper.oninput = () => results.replaceChildren();
paper.onkeydown = event => { if (event.key === "Enter") button("resolve-paper").click(); };
button("resolve-paper").onclick = async () => {
  if (busy) return;
  panel.inert = busy = true;
  results.replaceChildren();
  error.textContent = "";
  try {
    const records = await invoke<RecordAccess[]>("access_resolve", { paper: paper.value.trim() });
    results.replaceChildren(...records.map(record => {
      const [kind, value] = Object.entries(record.version)[0];
      const title = [kind.toUpperCase() + " " + value, record.source_id, ...record.issns].filter(Boolean).join(" · ");
      const services = record.service_ids.map(serviceName);
      if (!services.length) return summary(title, ["无默认服务，可直接访问公开文献"]);
      if (services.length === 1) return summary(title, ["默认服务 · " + services[0]]);
      const choices = document.createElement("select");
      choices.setAttribute("aria-label", "本次访问服务");
      choices.replaceChildren(new Option("请选择本次访问服务", ""),
        ...services.map((name, i) => new Option(name, record.service_ids[i])));
      const box = summary(title, []);
      box.append(choices);
      return box;
    }));
    results.scrollIntoView({ block: "nearest" });
  } catch (reason) {
    error.textContent = String(reason);
    panel.scrollTop = 0;
  } finally {
    panel.inert = busy = false;
  }
};
