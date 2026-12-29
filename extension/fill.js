// Chrome copies the function into an isolated scripting world without module bindings.
export function fillPage(action, requestId, url, credentials, creating = false) {
  const key = "passmanagerFillTarget";
  const previous = globalThis[key];
  delete globalThis[key];
  if (window !== window.top || location.href !== url || document.visibilityState !== "visible") {
    return "stale";
  }

  const registration = /(?:^|[^\p{L}\p{N}])(?:sign[\s_/-]*up|register|registration|create[\s_/-]*(?:an?[\s_/-]*)?account|(?:reset|change|confirm|new)[\s_/-]*(?:your[\s_/-]+)?password|password[\s_/-]*(?:reset|change|confirm|new)|регистрац\p{L}*|зарегистрир\p{L}*|создать\s+аккаунт|новый\s+пароль|повторите\s+пароль|(?:сменить|изменить|сбросить)\s+пароль)(?=$|[^\p{L}\p{N}])/iu;
  const identity = /(?:^|[^\p{L}\p{N}])(?:user(?:[\s_-]*(?:name|id))?|e[\s_-]*mail|login|логин)(?=$|[^\p{L}\p{N}])/iu;
  const identityTypes = ["text", "email", "tel"];
  const codeTypes = ["text", "tel", "number", "password"];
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
      // Only our bundled practice page may use its own non-HTTPS URL.
      if (url === "chrome-extension://encoakhnddikoppeaccgnnoaoknkbcna/test.html" &&
          target.href === url && !raw) return target;
      if (target.protocol === "https:" && target.origin === location.origin &&
          !target.username && !target.password) return target;
    } catch {
      return null;
    }
    return null;
  }

  function primaryInput() {
    if (action === "totp") {
      const explicitCodes = inputs.filter((input) => autocomplete(input, "one-time-code") && usable(input));
      return explicitCodes.length === 1 ? explicitCodes[0] : null;
    }
    if (action !== "login") return null;
    const passwords = inputs.filter((input) => input.type === "password" && usable(input));
    if (passwords.length) return passwords.length === 1 ? passwords[0] : null;
    const usernames = inputs.filter((input) =>
      identityTypes.includes(input.type) && autocomplete(input, "username") && usable(input));
    return usernames.length === 1 ? usernames[0] : null;
  }

  function loginFields(primary, formInputs) {
    const passwords = formInputs.filter((input) => input.type === "password");
    const textInputs = formInputs.filter((input) => identityTypes.includes(input.type) && usable(input));
    // A read-only / hidden identity can change while the desktop approval is
    // pending. Do not treat such a form as an independent password step.
    const identities = formInputs.filter(input => input !== primary &&
      (autocomplete(input, "username") || input.type === "email" ||
        [...hints(input), ...(input.labels ?? [])].some(value => hasMarker(identity, value?.textContent ?? value))));
    if (identities.some(input => !textInputs.includes(input)) ||
        identities.length > (primary.type === "password" ? 1 : 0)) return null;
    const explicit = textInputs.filter((input) => autocomplete(input, "username"));
    if (primary.type !== "password") {
      if (passwords.length || explicit.length !== 1) return null;
      return { result: "username", targets: [primary], keys: ["username"] };
    }
    if (passwords.length !== 1 || primary.value ||
        autocomplete(primary, "one-time-code") || autocomplete(primary, "username")) return null;

    const candidates = explicit.length ? explicit : textInputs.filter(
      (input) => !autocomplete(input, "one-time-code") &&
        (input.type === "email" || [...hints(input), ...(input.labels ?? [])]
          .some((value) => hasMarker(identity, value?.textContent ?? value))),
    );
    if (candidates.length === 1) {
      return { result: "ready", targets: [candidates[0], primary], keys: ["username", "password"] };
    }
    if (!textInputs.length && autocomplete(primary, "current-password")) {
      return { result: "password", targets: [primary], keys: ["password"] };
    }
    return null;
  }

  function codeFields(primary, formInputs) {
    if (!codeTypes.includes(primary.type) || primary.value) return null;
    let targets = [primary];
    if (primary.maxLength === 1) {
      const index = formInputs.indexOf(primary);
      targets = formInputs.filter((input) => codeTypes.includes(input.type) && input.maxLength === 1);
      if (targets.length < 6 || targets.length > 8 || targets.some((input, offset) =>
        input !== formInputs[index + offset] || input.value || !usable(input) ||
        (offset > 0 && !["", "on", "off"].includes(input.autocomplete.toLowerCase().trim())),
      )) return null;
    }
    return { result: "ready", targets, keys: ["code"] };
  }

  function fields() {
    const primary = primaryInput();
    const form = primary?.form;
    if (!form || form.getAttribute("method")?.toLowerCase() !== "post") return null;

    const formInputs = inputs.filter((input) => input.form === form);
    if (formInputs.some((input) => autocomplete(input, "new-password"))) return null;
    const selection = action === "login" ? loginFields(primary, formInputs) : codeFields(primary, formInputs);
    if (!selection) return null;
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
      ...Array.from(form.querySelectorAll("legend, h1, h2, h3"), (heading) => heading.textContent),
      ...selection.targets.flatMap((input) => [
        ...hints(input), ...Array.from(input.labels ?? [], (label) => label.textContent),
      ]),
      ...submitters.flatMap((control) => [...hints(control), control.textContent, control.value]),
    ];
    if (labels.some((label) => hasMarker(registration, label))) return null;
    const formShape = JSON.stringify([
      labels,
      form.getAttribute("target"), form.getAttribute("enctype"),
      submitActions.map((target) => target.href),
      formInputs.map((input) => [
        ...hints(input), input.type, input.autocomplete, input.name, input.maxLength,
        input.inputMode, input.pattern, input.readOnly, input.matches(":disabled"),
      ]),
      submitters.map((control) => [
        control.type, control.getAttribute("formtarget"), control.getAttribute("formenctype"),
      ]),
      selection.targets.map((input) => input.value),
    ]);
    return { ...selection, form, formInputs, submitters, formShape };
  }

  const target = fields();
  if (credentials === undefined || (creating && credentials === null)) {
    if (!target) return "no_form";
    globalThis[key] = { requestId, action, ...target };
    setTimeout(() => {
      if (globalThis[key]?.requestId === requestId) delete globalThis[key];
    }, creating ? 190_000 : 70_000);
    return target.result;
  }

  function sameElements(a, b) {
    return a.length === b.length && a.every((element, index) => element === b[index]);
  }

  if (!target || previous?.requestId !== requestId || previous.form !== target.form ||
      previous.action !== action || previous.result !== target.result || previous.formShape !== target.formShape ||
      !sameElements(previous.targets, target.targets) ||
      !sameElements(previous.formInputs, target.formInputs) ||
      !sameElements(previous.submitters, target.submitters)) return "stale";

  if (!credentials || ["username", "password", "code"].some((part) =>
    target.keys.includes(part)
      ? typeof credentials[part] !== "string" || !credentials[part]
      : Object.hasOwn(credentials, part),
  )) return "no_form";

  let parts = target.keys.map((part) => credentials[part]);
  if (action === "totp") {
    if (!/^[0-9]+$/.test(credentials.code)) return "no_form";
    if (target.targets.length > 1) {
      if (credentials.code.length !== target.targets.length) return "no_form";
      parts = Array.from(credentials.code);
    }
  }
  const values = target.targets.map((input, index) => [input, parts[index]]);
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
