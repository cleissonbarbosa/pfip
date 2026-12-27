import "./alert_preview.ffi.mjs";
import "./chart_element.ffi.mjs";
import { main } from "../../build/dev/javascript/pfip_web/pfip_web.mjs";

const mount = () => {
  if (typeof document !== "undefined" && document.getElementById("app")) {
    main();
  }
};

if (typeof document !== "undefined") {
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mount, { once: true });
  } else {
    mount();
  }
}

export { main };
