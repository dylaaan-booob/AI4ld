// Recheck the chosen action in this Document. Keep successful controls in
// the renderer only. CEF still verifies the actual request and destination.
({selector, method, url, target}) => {
    const controls = [...document.querySelectorAll(selector)].filter(el => !el.matches(":disabled"));
    const [first] = controls;
    if (!first) return false;
    const repeated = controls.length > 1;
    let reference;
    for (const control of controls) {
        const form = control.form || (control instanceof HTMLFormElement && control);
        const submitter = form && control !== form ? control : null;
        const destination = (submitter?.hasAttribute("formtarget") ? submitter.formTarget :
            (form || control).target) || document.querySelector("base[target]")?.target || "_self";
        if (destination !== target) return false;
        // Equivalent native submissions can share an action. Arbitrary page
        // scripts and file inputs cannot be compared by URL or filename.
        if (repeated && (control.onclick || form?.onsubmit)) return false;
        if (form) {
            const verb = submitter?.hasAttribute("formmethod") ? submitter.formMethod : form.method;
            if (verb.toUpperCase() !== method) return false;
            const action = new URL(submitter?.hasAttribute("formaction") ? submitter.formAction : form.action);
            action.hash = "";
            const data = method === "GET" || repeated ? new FormData(form, submitter) : null;
            if (repeated) {
                if (first instanceof HTMLAnchorElement) return false;
                const encoding = submitter?.hasAttribute("formenctype") ? submitter.formEnctype : form.enctype;
                const fields = [...data];
                reference ??= {href: action.href, encoding, fields};
                if (action.href !== reference.href || encoding !== reference.encoding ||
                    fields.length !== reference.fields.length || fields.some(([name, value], i) =>
                        typeof value !== "string" || name !== reference.fields[i][0] ||
                        value !== reference.fields[i][1])) return false;
            }
            if (method === "GET") action.search = new URLSearchParams(data);
            if (action.href !== url) return false;
        } else if (control instanceof HTMLAnchorElement) {
            if (method !== "GET" || control.href.split("#")[0] !== url) return false;
            if (repeated && (!(first instanceof HTMLAnchorElement) ||
                control.getAttribute("download") !== first.getAttribute("download") ||
                control.referrerPolicy !== first.referrerPolicy || control.rel !== first.rel)) return false;
        } else if (repeated) return false;
    }
    if (!first.isConnected || first.matches(":disabled")) return false;
    if (first instanceof HTMLFormElement) first.requestSubmit();
    else first.click();
    return true;
}
