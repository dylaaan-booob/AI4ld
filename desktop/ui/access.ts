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
const credentialEditor = element("credential-editor");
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
  stopDiscovery();
  error.textContent = "";
  clearCredentials();
  for (const part of [credentialEditor, overview, schoolEditor, serviceEditor, mappingEditor]) part.hidden = part !== view;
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
  stopDiscovery();
  clearCredentials();
  panel.hidden = !panel.hidden;
  button("access").setAttribute("aria-expanded", String(!panel.hidden));
  if (!panel.hidden) {
    credentialEditor.hidden = overview.hidden = schoolEditor.hidden = mappingEditor.hidden = serviceEditor.hidden = true;
    void load();
  }
}
window.addEventListener("service-presented", () => {
  clearCredentials();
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
  clearSelection();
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
    if (!product?.unavailable_reason) row.prepend(choice(service));
    if (!product?.unavailable_reason) serviceControls(service, summary, row);
    row.append(edit, remove);
    return row;
  }));
  results.replaceChildren();

  element("mapping-list").replaceChildren(...settings.mappings.map(mapping => {
    const row = document.createElement("div");
    row.className = "row";
    row.append(summary(sourceName(mapping.source), [serviceName(mapping.service_id)]),
      action("edit-mapping", "修改", () => editMapping(mapping)),
      action("unmap danger", "解除", () => load({action: "unmap", revision: mapping.revision})));
    return row;
  }));
  show(overview);
  void batches();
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

function clearCredentials() {
  input("xmu-user").value = input("xmu-password").value = "";
}

async function credentials(edit: object | "delete" | null) {
  if (busy) return;
  busy = panel.inert = true;
  clearCredentials();
  error.textContent = "";
  const status = element("credential-status");
  const remove = button("delete-credentials");
  status.textContent = "正在访问系统钥匙串…";
  try {
    const saved = await invoke<boolean>("xmu_credentials", { edit });
    status.textContent = (saved ? "已保存" : "未保存") + " · 仅用于厦门大学 CARSI 登录。也可以在原页手动登录。";
    remove.hidden = !saved;
    remove.textContent = "删除凭据";
    button("save-credentials").textContent = saved ? "更新凭据" : "保存凭据";
  } catch (reason) {
    status.textContent = "";
    error.textContent = String(reason);
  } finally {
    busy = panel.inert = false;
  }
}

button("edit-credentials").onclick = () => {
  show(credentialEditor);
  void credentials(null);
};
button("save-credentials").onclick = () => credentials({save: {
  username: input("xmu-user").value.trim(), password: input("xmu-password").value,
}});
button("delete-credentials").onclick = () => {
  const remove = button("delete-credentials");
  if (remove.textContent === "确认删除") void credentials("delete");
  else remove.textContent = "确认删除";
};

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
      const route = product?.unavailable_reason ?? (product?.wayfless_url_template && product.production !== "Web of Science" ? "WAYFless" : "Portal");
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

type Attempt = {
  id:string, settled:boolean, outcome:string, error?:string, target_page_id?:number,
  reason?: "carsi_session_expired" | "institution_credentials_rejected" | "institution_credentials_changed", dispatched?:boolean
};
type ServiceStatus = {
  latest: Attempt | null,
  prepared: boolean,
  page: { original_document: boolean, occupied: boolean, closing: boolean, error?: string } | null
};

// A later CLI or article request can change the service's latest call.
// Keep the settings panel's own receipt across refreshes until settlement.
const guiCalls = new Map<string, string>();

const phases: Record<string,string> = {
  Queued: "排队中", Preparing: "正在准备", Opened: "目标已打开", Cancelled: "已取消",
  Cancelling: "正在取消", TimingOut: "已超时，正在关闭", TimedOut: "准备超时", Unconfirmed: "无法确认准备结局，请检查会话"
};

function attemptText(attempt: Attempt) {
  if (attempt.reason === "carsi_session_expired")
    return "CARSI 资源访问会话已失效" + (attempt.dispatched ? "" : "，未发起访问");
  if (attempt.reason === "institution_credentials_changed")
    return "厦大凭据已变更，请重新准备";
  if (attempt.reason === "institution_credentials_rejected")
    return "机构拒绝了登录凭据" + (attempt.dispatched ? "，请核对账号和密码" : "，未发起访问");
  return attempt.error ?? phases[attempt.outcome] ?? attempt.outcome;
}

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
  let submitting = false;
  async function run(action: "open" | "submit" | "status" | "cancel") {
    if (action === "status" && submitting) return;
    if (action === "submit") submitting = true;
    const current = ++version;
    window.clearTimeout(timer);
    if (action !== "status") {
      open.disabled = prepare.disabled = cancel.disabled = true;
      state.textContent = action === "cancel" ? "正在请求取消…" : "正在准备…";
    }
    try {
      const own = action === "status" && guiCalls.get(service.id);
      const request = {
        id: own || (action === "cancel" ? attempt : service.id),
        revision: service.revision, action: own ? "progress" : action
      };
      const { latest, prepared, page } = await invoke<ServiceStatus>("access_service", { request });
      if (current !== version) return;
      if (action === "submit" && latest && !latest.settled) guiCalls.set(service.id, latest.id);
      if (latest?.settled && (own || action === "cancel")) {
        if (guiCalls.get(service.id) === latest.id) guiCalls.delete(service.id);
        return run("status");
      }
      attempt = latest?.id;
      const parts: string[] = [];
      if (latest) parts.push(latest.id.slice(0,8),
        (latest.outcome === "Failed" ? "最近准备失败 · " : "") + attemptText(latest));
      parts.push(prepared ? "本会话已准备" : "尚未准备");
      if (page) {
        parts.push(page.closing ? "正在关闭" : page.original_document ? "保留原文档" : "文档已变化");
        if (page.occupied) parts.push("占用中，仅可查看");
        if (page.error) parts.push(page.error);
      } else if (prepared) parts.push("服务页已关闭");
      state.textContent = parts.join(" · ");
      const active = !!latest && !latest.settled;
      prepare.disabled = !!page?.occupied || !!page?.closing ||
        (active && (guiCalls.has(service.id) || !["Preparing", "Queued"].includes(latest.outcome)));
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
    } finally {
      if (action === "submit") submitting = false;
    }
  }
  row.addEventListener("refresh-progress", () => void run("status"));
  void run("status");
}

window.addEventListener("preparation", () => {
  if (!panel.hidden && !overview.hidden) {
    for (const row of [...Array.from(list.children), ...Array.from(results.querySelectorAll(".row"))])
      row.dispatchEvent(new Event("refresh-progress"));
    if (!submitting) void batches();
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
  const discover = button("discover");
  const report = element("discovery-result");
  let chosen = Boolean(current);
  function update() {
    const journal = type.value === "journal";
    element("mapping-number").hidden = element("discovery").hidden = !journal;
    element("mapping-id-label").textContent = journal ? "OpenAlex Source ID（可选，用于区分同号期刊）" : "会议 OpenAlex Source ID";
    discover.disabled = !issn.value.trim();
    button("save-mapping").disabled = !(journal ? issn : id).value.trim() || !services.value;
  }
  function reset() {
    stopDiscovery();
    report.replaceChildren();
    services.replaceChildren(new Option("请选择服务", ""),
      ...settings.services.map(s => new Option(serviceName(s.id), s.id)));
    chosen = Boolean(current);
    if (current) services.value = current.service_id;
    update();
  }
  function choose(value: string) {
    services.value = value;
    chosen = true;
    update();
  }
  services.onchange = () => choose(services.value);
  type.onchange = issn.oninput = id.oninput = reset;
  reset();
  (current ? services : issn).focus();
  discover.onclick = async () => {
    if (pending) {
      stopDiscovery();
      report.replaceChildren();
      return;
    }
    if (!chosen) reset();
    pending = crypto.randomUUID();
    const request = pending;
    discover.textContent = "取消查询";
    report.textContent = "正在查询 GOKB…";
    try {
      const result = await invoke<Discovery>("access_discover", {
        request, issn: issn.value, sourceId: id.value.trim() || null,
      });
      if (request !== pending) return;
      showEvidence(report, result, candidate => {
        const options = settings.services.filter(s => s.entry.kind === "carsi" && s.entry.production === candidate.production);
        const row = document.createElement("div");
        row.className = "choices";
        if (candidate.unavailable_reason) return row;
        const values = options.map(s => s.id);
        if (!options.length) {
          const value = "new:" + candidate.production;
          values.push(value);
          if (![...services.options].some(o => o.value === value)) {
            services.add(new Option("新建 CARSI · " + candidate.production, value));
          }
        }
        if (!chosen && result.suggestion === candidate.production && values.length === 1) {
          services.value = values[0];
        }
        for (const value of values) {
          row.append(action("choose-candidate", values.length === 1 ? "选用" : "选用 " + value.slice(0,8), () => choose(value)));
        }
        return row;
      });
    } catch (reason) {
      if (request === pending) report.textContent = "查询失败 · " + String(reason);
    } finally {
      if (request === pending) {
        pending = undefined;
        discover.textContent = "查询 GOKB";
        update();
      }
    }
  };
  button("save-mapping").onclick = () => {
    stopDiscovery();
    const target = type.value === "journal"
      ? {kind: "journal", issn: issn.value, source_id: id.value.trim() || null}
      : {kind: "conference", source_id: id.value};
    if (services.value.startsWith("new:")) {
      void load({action: "map_carsi", production: services.value.slice(4), issn: issn.value,
        source_id: target.source_id, revision: current?.revision});
    } else {
      void load({action: "map", service_id: services.value, target, revision: current?.revision});
    }
  };
}

let pending: string | undefined;
function stopDiscovery() {
  if (!pending) return;
  void invoke("cancel_discovery", {request: pending});
  pending = undefined;
  button("discover").textContent = "查询 GOKB";
}

const outcomes = {
  unique: "唯一可靠匹配", ambiguous: "多项匹配，请核对期刊与产品",
  no_results: "未查到期刊", unresolved: "已查到期刊，未匹配到可靠产品",
};
type Candidate = {
  production: string, product_name: string, product_host: string | null, redirect_target_host: string | null,
  reliable: boolean, ebook: boolean, unavailable_reason: string | null,
  evidence: {platform_uuid:string, host_match:boolean, product_name_match:boolean, production_match:boolean, conflicting_hosts:boolean}[],
};
type Discovery = {
  status: keyof typeof outcomes, suggestion: string | null, issns: string[], candidates: Candidate[],
  journals: {uuid:string, name:string, matched_issns:string[]}[],
  tipps: {uuid:string, journal_uuid:string, package_uuid:string, package_name:string, platform_uuid:string}[],
  platforms: {uuid:string, name:string, host:string|null}[],
};

function showEvidence(box: HTMLElement, data: Discovery, choices: (c: Candidate) => HTMLElement) {
  box.replaceChildren(summary(outcomes[data.status], [data.issns.join(" · ") + " · 未核实订阅权限"]));
  const journals = new Map(data.journals.map(j => [j.uuid, j]));
  const platforms = new Map(data.platforms.map(p => [p.uuid, p]));
  function links(ids: string[], title: string) {
    const section = document.createElement("details");
    const label = document.createElement("summary");
    label.textContent = title;
    section.append(label);
    for (const tipp of data.tipps.filter(t => ids.includes(t.platform_uuid))) {
      const journal = journals.get(tipp.journal_uuid)!;
      const platform = platforms.get(tipp.platform_uuid)!;
      section.append(summary(journal.name + " · " + journal.matched_issns.join(" / "), [
        "期刊 " + journal.uuid, platform.name + " · " + platform.uuid,
        tipp.package_name + " · " + tipp.package_uuid, "TIPP " + tipp.uuid,
      ]));
    }
    return section;
  }
  for (const c of data.candidates) {
    const title = [...new Set([c.production, c.product_name])].join(" · ");
    const facts = [c.product_host, c.redirect_target_host].filter(Boolean).join(" → ");
    const details = c.evidence.map(e => {
      const p = platforms.get(e.platform_uuid)!;
      return [p.name, p.host, e.host_match && "Host 匹配", (e.production_match || e.product_name_match) && "产品名匹配",
        e.conflicting_hosts && "Host 冲突"].filter(Boolean).join(" · ");
    });
    const card = summary(title, [facts, ...details, c.ebook ? "含电子书" : "", c.unavailable_reason ?? ""].filter(Boolean));
    const row = document.createElement("div");
    row.className = "row";
    row.append(card, choices(c));
    box.append(row, links(c.evidence.map(e => e.platform_uuid), "期刊、平台与资源包"));
  }
  if (data.journals.length) {
    const all = links([...platforms.keys()], "全部期刊与 Current TIPP（" + data.tipps.length + "）");
    for (const j of journals.values()) all.append(summary(j.name,[j.uuid, j.matched_issns.join(" / ")]));
    box.append(all);
  }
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
      const controls = document.createElement("div");
      choices.onchange = () => {
        controls.replaceChildren();
        const selected = settings.services.find(s => s.id === choices.value);
        if (!selected) {
          if (choices.value) controls.textContent = "服务已变更，请重新读取配置";
          return;
        }
        const row = document.createElement("div");
        row.className = "row";
        const state = document.createElement("div");
        state.className = "summary";
        row.append(state);
        serviceControls(selected, state, row);
        controls.append(row);
        row.scrollIntoView({block:"nearest"});
      };
      box.append(choices, controls);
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

const chosen = new Map<HTMLButtonElement, Service>();
const prepareBatch = button("prepare-batch");
const batchesBox = element("batch");
const batchChoice = select("batch-choice");
const retryBatch = button("retry-batch");
const cancelBatch = button("cancel-batch");
let submitting = false;
let batchTimer: number | undefined;
let batchVersion = 0;

function clearSelection() {
  for (const item of chosen.keys()) {
    item.setAttribute("aria-pressed", "false");
    item.textContent = "";
  }
  chosen.clear();
  prepareBatch.textContent = "准备所选服务";
  prepareBatch.disabled = true;
}

function choice(service: Service) {
  const item = action("choose-service", "", () => {
    if (chosen.has(item)) chosen.delete(item);
    else chosen.set(item, service);
    item.setAttribute("aria-pressed", String(chosen.has(item)));
    item.textContent = "";
    let index = 0;
    for (const selected of chosen.keys()) selected.textContent = String(++index);
    prepareBatch.disabled = chosen.size === 0;
    prepareBatch.textContent = chosen.size ? `准备所选服务（${chosen.size}）` : "准备所选服务";
  });
  item.setAttribute("aria-pressed", "false");
  item.title = "选择 " + serviceName(service.id).split(" · ")[0];
  item.setAttribute("aria-label", item.title);
  return item;
}

type Batch = {
  batch_id: string, settled: boolean,
  items: {service_id:string, latest:Attempt}[]
};
function showBatch(report: Batch) {
  const opened = report.items.filter(item => item.latest.outcome === "Opened").length;
  element("batch-progress").textContent = `已打开 ${opened} / ${report.items.length}`;
  element("batch-items").replaceChildren(...report.items.map(({service_id, latest}) => {
    const row = document.createElement("li");
    const title = document.createElement("span");
    title.textContent = serviceName(service_id) + "　";
    const page = latest.target_page_id ? " · 页面 " + latest.target_page_id : "";
    row.append(title, attemptText(latest) + page);
    return row;
  }));
  retryBatch.hidden = !report.settled || opened === report.items.length;
  cancelBatch.hidden = !report.items.some(item => ["Queued", "Preparing"].includes(item.latest.outcome));
  batchesBox.hidden = false;
}

async function batches(request?: {action:string, id?:string, services?:string[][]}) {
  if (submitting) return;
  const version = ++batchVersion;
  window.clearTimeout(batchTimer);
  const changing = request && request.action !== "progress";
  if (changing) {
    submitting = true;
    overview.inert = true;
    error.textContent = "";
  }
  try {
    const submitted = request ? await invoke<Batch>("access_batch", {request}) : undefined;
    const ids = await invoke<string[]>("access_batches");
    if (version !== batchVersion) return;
    const id = submitted?.batch_id ?? ids[0];
    if (!id) {
      batchesBox.hidden = true;
      return;
    }
    batchChoice.replaceChildren(...ids.map(key => new Option("批次 " + key.slice(0,8), key)));
    batchChoice.value = id;
    if (request?.services) clearSelection();
    const report = submitted ?? await invoke<Batch>("access_batch", {request:{action:"progress",id}});
    if (version !== batchVersion) return;
    showBatch(report);
    if (!report.settled && !report.items.some(i => i.latest.outcome === "Unconfirmed")) {
      batchTimer = window.setTimeout(() => {
        if (!panel.hidden && !overview.hidden) void batches({action:"progress",id});
      }, 400);
    }
  } catch (reason) {
    if (version === batchVersion) error.textContent = String(reason);
  } finally {
    if (changing) submitting = overview.inert = false;
  }
}

prepareBatch.onclick = () => batches({action:"submit", services:[...chosen.values()].map(s => [s.id, s.revision])});
batchChoice.onchange = () => batches({action:"progress",id:batchChoice.value});
cancelBatch.onclick = () => batches({action:"cancel",id:batchChoice.value});
retryBatch.onclick = () => batches({action:"retry",id:batchChoice.value});
