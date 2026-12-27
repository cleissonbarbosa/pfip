// The trigger is a real link. Only hover and keyboard focus open the preview.
class AlertPreview extends HTMLElement {
  connectedCallback() {
    this.listeners = new AbortController();
    const { signal } = this.listeners;
    const bell = () => this.querySelector(".pfip-bell");
    const panel = () => this.querySelector(".pfip-alert-preview");
    const show = () => {
      if (this.hasAttribute("data-open")) return;
      const rect = bell().getBoundingClientRect();
      const popup = panel();
      popup.style.setProperty("--bell-bottom", rect.bottom + "px");
      popup.style.setProperty("--bell-center", (rect.left + rect.right) / 2 + "px");
      this.setAttribute("data-open", "");
      bell().setAttribute("aria-expanded", "true");
      popup.showPopover?.();
      popup.firstElementChild.scrollTop = 0;
    };
    const close = () => {
      if (!this.hasAttribute("data-open")) return;
      this.removeAttribute("data-open");
      bell().setAttribute("aria-expanded", "false");
      panel().hidePopover?.();
    };
    this.addEventListener("pointerenter", (event) => {
      if (event.pointerType !== "touch") show();
    }, { signal });
    this.addEventListener("pointerleave", () => {
      // Mouse clicks can leave the link focused after SPA navigation.
      if (!bell().matches(":focus-visible") && !panel().matches(":focus-within")) close();
    }, { signal });
    this.addEventListener("focusin", (event) => {
      if (event.target === bell() && event.target.matches(":focus-visible")) show();
    }, { signal });
    this.addEventListener("focusout", (event) => {
      if (!this.contains(event.relatedTarget)) close();
    }, { signal });
    this.addEventListener("click", (event) => {
      if (event.target.closest("a")) close();
    }, { signal });
    document.addEventListener("keydown", (event) => {
      if (event.key !== "Escape" || !this.hasAttribute("data-open")) return;
      if (panel().contains(document.activeElement)) bell().focus();
      close();
    }, { signal });
    window.addEventListener("resize", close, { signal });
  }

  disconnectedCallback() {
    this.listeners.abort();
  }
}

customElements.define("pfip-alert-preview", AlertPreview);
