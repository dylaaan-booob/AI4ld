// Execute in the exact Document identified by the caller. A fresh navigation
// must still match the chosen method, URL and destination at the CEF boundary.
({selector, method, url, target}) => {
    const controls = document.querySelectorAll(selector);
    if (controls.length !== 1) return false;
    const control = controls[0];
    const form = control.form || (control instanceof HTMLFormElement && control);
    const submitter = form && control !== form ? control : null;
    const destination = (submitter?.hasAttribute("formtarget") ? submitter.formTarget :
        (form || control).target) || document.querySelector("base[target]")?.target || "_self";
    if (destination !== target) return false;
    if (form) {
        const verb = submitter?.hasAttribute("formmethod") ? submitter.formMethod : form.method;
        if (verb.toUpperCase() !== method) return false;
        const action = new URL(submitter?.hasAttribute("formaction") ? submitter.formAction : form.action);
        if (method === "GET") action.search = new URLSearchParams(new FormData(form, submitter));
        action.hash = "";
        if (action.href !== url) return false;
    } else if (control instanceof HTMLAnchorElement) {
        if (method !== "GET" || control.href.split("#")[0] !== url) return false;
    }
    if (control.matches(":disabled")) return false;
    if (control === form) form.requestSubmit();
    else control.click();
    return true;
}
