import { invoke } from "@tauri-apps/api/core";

const form = document.querySelector("form")!;
const address = document.querySelector("input")!;
const status = document.querySelector("output")!;

form.onsubmit = async (event) => {
  event.preventDefault();
  status.value = "";
  try {
    await invoke("navigate", { address: address.value });
    closePage.disabled = false;
  } catch (error) {
    status.value = String(error);
  }
};

const closePage = document.querySelector<HTMLButtonElement>("#close")!;
closePage.onclick = () => invoke("close_page");
document.querySelector<HTMLButtonElement>("#exit")!.onclick = () => invoke("exit");
window.addEventListener("closed", () => {
  closePage.disabled = true;
  status.value = "";
  address.value = "";
  address.focus();
});

window.addEventListener("load-error", event => {
  status.title = status.value = "加载失败 " + (event as CustomEvent<string>).detail;
});
window.addEventListener("address", event => {
  address.value = (event as CustomEvent<string>).detail;
});
