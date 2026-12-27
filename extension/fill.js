// Chrome copies the function into an isolated scripting world without module bindings.
export function fillPage(action, requestId, url, credentials) {
  const key = "passmanagerFillTarget";
  const previous = globalThis[key];
  if (credentials) delete globalThis[key];
  if (window !== window.top || location.href !== url || document.visibilityState !== "visible") {
    return "stale";
  }

  const registration = /(?:^|[^\p{L}\p{N}])(?:sign[\s_-]*up|register|registration|create[\s_-]*(?:an?[\s_-]*)?account|reset[\s_-]*password|change[\s_-]*password|confirm[\s_-]*password|password[\s_-]*confirm|new[\s_-]*password|password[\s_-]*new|регистрац\p{L}*|зарегистрир\p{L}*|создать\s+аккаунт|новый\s+пароль|повторите\s+пароль)(?=$|[^\p{L}\p{N}])/iu;
  const identity = /(?:^|[^\p{L}\p{N}])(?:user(?:[\s_-]*(?:name|id))?|e[\s_-]*mail|login|логин)(?=$|[^\p{L}\p{N}])/iu;
  const inputs = Array.from(document.querySelectorAll("input"));

  function hints(element) {
    return [element.id, element.getAttribute("name"), element.getAttribute("aria-label")];
  }

  function hasMarker(pattern, value) {
    return typeof value === "string" &&
      pattern.test(value.replace(/([a-z])([A-Z])/g, "$1 $2"));
  }

  function autocomplete(input, field) {
    const tokens = input.autocomplete.toLowerCase().trim().split(/\s+/);
    if (tokens.at(-1) === "webauthn") tokens.pop();
    return tokens.at(-1) === field;
  }

  function usable(input) {
    if (input.matches(":disabled") || input.readOnly ||
        input.closest('[hidden], [inert], [aria-hidden="true"]')) return false;
    if (!input.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
    const { left, top, right, bottom } = input.getBoundingClientRect();
    const visibleLeft = Math.max(left, 0);
    const visibleTop = Math.max(top, 0);
    const visibleRight = Math.min(right, window.innerWidth);
    const visibleBottom = Math.min(bottom, window.innerHeight);
    if (visibleRight - visibleLeft < 8 || visibleBottom - visibleTop < 8) return false;
    return document.elementFromPoint(
      (visibleLeft + visibleRight) / 2,
      (visibleTop + visibleBottom) / 2,
    ) === input;
  }

  function submissionUrl(raw) {
    try {
      if (raw && !raw.trim()) return null;
      const target = raw ? new URL(raw, document.baseURI) : new URL(url);
      if (target.protocol === "https:" && target.origin === location.origin &&
          !target.username && !target.password) return target;
    } catch {
      return null;
    }
    return null;
  }

  function fields() {
    const isLogin = action === "login";
    const primary = inputs.filter((input) => (
      isLogin ? input.type === "password" : autocomplete(input, "one-time-code")
    ) && usable(input));
    if (primary.length !== 1) return null;
    const secret = primary[0];
    const form = secret.form;
    if (!form || form.getAttribute("method")?.toLowerCase() !== "post" || secret.value) return null;
    if (isLogin && autocomplete(secret, "one-time-code")) return null;

    const formInputs = inputs.filter((input) => input.form === form);
    if (formInputs.some((input) => autocomplete(input, "new-password"))) return null;
    const submitters = Array.from(document.querySelectorAll("input, button")).filter(
      (control) => control.form === form && ["submit", "image"].includes(control.type),
    );
    if (submitters.some((control) => control.hasAttribute("formmethod") &&
        control.getAttribute("formmethod").toLowerCase() !== "post")) return null;
    const submitActions = [
      submissionUrl(form.getAttribute("action")),
      ...submitters.filter((control) => control.hasAttribute("formaction"))
        .map((control) => submissionUrl(control.getAttribute("formaction"))),
    ];
    if (submitActions.some((target) => !target)) return null;
    const labels = [
      ...hints(form),
      location.pathname,
      ...submitActions.map((target) => target.pathname),
      ...hints(secret),
      ...Array.from(secret.labels ?? [], (label) => label.textContent),
      ...submitters.flatMap((control) => [...hints(control), control.textContent, control.value]),
    ];
    if (labels.some((label) => hasMarker(registration, label))) return null;

    let username = null;
    if (isLogin) {
      if (formInputs.filter((input) => input.type === "password").length !== 1) return null;
      const textInputs = formInputs.filter(
        (input) => ["text", "email", "tel"].includes(input.type) && usable(input),
      );
      const explicit = textInputs.filter((input) => autocomplete(input, "username"));
      const candidates = explicit.length ? explicit : textInputs.filter(
        (input) => !autocomplete(input, "one-time-code") &&
          (input.type === "email" || [...hints(input), ...(input.labels ?? [])]
            .some((value) => hasMarker(identity, value?.textContent ?? value))),
      );
      if (candidates.length !== 1) return null;
      username = candidates[0];
    } else if (!["text", "tel", "number", "password"].includes(secret.type)) {
      return null;
    }

    return { form, secret, username, submitters, actions: submitActions.map((target) => target.href) };
  }

  const target = fields();
  if (!credentials) {
    if (!target) return "no_form";
    globalThis[key] = { requestId, ...target };
    setTimeout(() => {
      if (globalThis[key]?.requestId === requestId) delete globalThis[key];
    }, 70_000);
    return "ready";
  }

  if (!target || previous?.requestId !== requestId || previous.form !== target.form ||
      previous.secret !== target.secret || previous.username !== target.username ||
      previous.submitters.length !== target.submitters.length ||
      previous.submitters.some((control, index) => control !== target.submitters[index]) ||
      previous.actions.length !== target.actions.length ||
      previous.actions.some((href, index) => href !== target.actions[index])) return "stale";

  const values = action === "login"
    ? [[target.username, credentials.username], [target.secret, credentials.password]]
    : [[target.secret, credentials.code]];
  if (values.some(([input, value]) => (input.value && input.value !== value) ||
      (input.maxLength >= 0 && value.length > input.maxLength))) return "no_form";

  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  const changed = values.filter(([input, value]) => input.value !== value);
  for (const [input, value] of changed) setValue.call(input, value);
  for (const [input] of changed) {
    if (input.isConnected && location.href === url) {
      input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    }
  }
  return "filled";
}
