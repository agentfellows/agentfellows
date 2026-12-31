// Models (RFC 0061, section 9): the provider profiles agents' runs go
// through, and what each compute tier runs on. Read by everyone; a profile
// added or changed and a tier set or cleared by an admin. A profile's key
// is named by its environment variable: the server never holds the key.

import { access, api, fresh } from "./api.js";
import { HARNESSES, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** The tiers an agent may name, 0 the smallest. */
const TIERS = [0, 1, 2, 3, 4, 5];
const KINDS = [
  ["anthropic", "Anthropic's API"],
  ["compatible", "Compatible with Anthropic's API"],
];

/**
 * A labelled field.
 * @param {string} id
 * @param {string} label
 * @param {HTMLElement} input
 * @param {string} [help]
 */
function field(id, label, input, help) {
  return h("div", { class: "field" }, h("label", { for: id }, label), input, help ? h("p", { class: "help" }, help) : null);
}

/**
 * A select with `value` chosen.
 * @param {string} id
 * @param {string} name
 * @param {string[][]} options value and label pairs
 * @param {string} [value]
 */
function select(id, name, options, value) {
  return h("select", { id, name, required: "" }, ...options.map(([v, label]) => h("option", { value: v, ...(v === value ? { selected: "" } : {}) }, label)));
}

/**
 * The Models page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function models(main, { signal, go }) {
  const [{ profiles }, { tiers }] = await Promise.all([
    api("GET", "/v1/profiles", undefined, signal),
    api("GET", "/v1/tiers", undefined, signal),
  ]);
  const sets = access.can("agents:write");
  const out = h("div");
  const profileName = new Map(profiles.map((/** @type {any} */ p) => [p.id, p.name]));
  const tierOf = new Map(tiers.map((/** @type {any} */ t) => [t.tier, t]));

  /**
   * Runs `step`, then draws the page again; a failure is shown above.
   * @param {() => Promise<unknown>} step
   */
  const then = async (step) => {
    out.replaceChildren();
    try {
      await fresh(step);
      go("/models");
    } catch (err) {
      out.replaceChildren(failure(err));
      out.scrollIntoView({ block: "nearest" });
    }
  };

  // The profile form: empty to add one, or filled in by a row's Change.
  /** @type {string | null} */
  let changing = null;
  const profileTitle = h("h2", {}, "Add a model provider");
  const fields = {
    name: h("input", { id: "p-name", name: "name", required: "", maxlength: "60", placeholder: "Main provider" }),
    kind: select("p-kind", "kind", KINDS, "anthropic"),
    service_url: h("input", { id: "p-url", name: "service_url", required: "", placeholder: "http://agent-workspace:8080" }),
    key_env: h("input", { id: "p-key", name: "key_env", required: "", pattern: "[A-Z_][A-Z0-9_]*", placeholder: "FELLA_AW_KEY" }),
    models: h("input", { id: "p-models", name: "models", placeholder: "claude-sonnet-5-5, claude-opus-5-5" }),
    upstream: h("input", { id: "p-upstream", name: "upstream", pattern: "[A-Za-z0-9_\\-]{0,64}", placeholder: "deepseek" }),
  };
  const cancel = h("button", { type: "button", class: "secondary", hidden: "" }, "Cancel");
  const profileForm = h(
    "form",
    { class: "fields" },
    field("p-name", "Name", fields.name),
    field("p-kind", "Kind", fields.kind),
    field("p-url", "Service", fields.service_url, "The Agent Workspace service its runs go through."),
    field("p-key", "Key variable", fields.key_env, "The environment variable that holds the service's key. The key itself is never sent here."),
    field("p-models", "Models", fields.models, "The models to offer, separated by commas. A new agent starts with the first."),
    field("p-upstream", "Upstream", fields.upstream, "The service's upstream provider to use, as named in its upstreams.toml. Empty for its default."),
    h("div", { class: "form-foot end" }, cancel, h("button", { type: "submit" }, "Save the provider")),
  );
  /** @param {any} [p] */
  const fill = (p) => {
    changing = p ? p.id : null;
    profileTitle.textContent = p ? `Change ${p.name}` : "Add a model provider";
    for (const [k, input] of Object.entries(fields)) {
      /** @type {HTMLInputElement} */ (input).value = p ? String(p[k] ?? "") : k === "kind" ? "anthropic" : "";
    }
    cancel.toggleAttribute("hidden", !p);
  };
  cancel.addEventListener("click", () => fill());
  profileForm.addEventListener("submit", (e) => {
    e.preventDefault();
    const f = new FormData(/** @type {HTMLFormElement} */ (profileForm));
    const body = {
      name: String(f.get("name")).trim(),
      kind: String(f.get("kind")),
      service_url: String(f.get("service_url")).trim(),
      key_env: String(f.get("key_env")).trim(),
      upstream: String(f.get("upstream") ?? "").trim(),
      models: String(f.get("models") ?? "")
        .split(",")
        .map((m) => m.trim())
        .filter(Boolean),
    };
    then(() => (changing ? api("PUT", `/v1/profiles/${changing}`, body) : api("POST", "/v1/profiles", body)));
  });

  // The tier form: a tier chosen, then what it runs on.
  const tierFields = {
    tier: select("t-tier", "tier", TIERS.map((t) => [String(t), `Tier ${t}`])),
    model: h("input", { id: "t-model", name: "model", required: "", placeholder: "claude-sonnet-5-5" }),
    profile_id: select("t-profile", "profile_id", profiles.map((/** @type {any} */ p) => [p.id, p.name])),
    harness: select("t-harness", "harness", HARNESSES.map((x) => [x, x]), "pi"),
    thinking: h("input", { id: "t-thinking", name: "thinking", type: "checkbox" }),
  };
  /** @param {number} n */
  const fillTier = (n) => {
    const t = tierOf.get(n);
    /** @type {HTMLSelectElement} */ (tierFields.tier).value = String(n);
    /** @type {HTMLInputElement} */ (tierFields.model).value = t?.model ?? "";
    if (t) /** @type {HTMLSelectElement} */ (tierFields.profile_id).value = t.profile_id;
    /** @type {HTMLSelectElement} */ (tierFields.harness).value = t?.harness ?? "pi";
    /** @type {HTMLInputElement} */ (tierFields.thinking).checked = Boolean(t?.thinking);
  };
  tierFields.tier.addEventListener("change", () => fillTier(Number(/** @type {HTMLSelectElement} */ (tierFields.tier).value)));
  const tierForm = h(
    "form",
    { class: "fields" },
    field("t-tier", "Tier", tierFields.tier),
    field("t-model", "Model", tierFields.model, "As the provider names it."),
    field("t-profile", "Provider", tierFields.profile_id),
    field("t-harness", "Harness", tierFields.harness, "The program that drives the model. talk runs without a sandbox."),
    h("ul", { class: "checklist" }, h("li", {}, h("label", {}, tierFields.thinking, h("span", {}, h("b", {}, "Thinking"), h("span", { class: "help" }, "The model reasons before it answers, where it can."))))),
    h("div", { class: "form-foot end" }, h("button", { type: "submit" }, "Set the tier")),
  );
  tierForm.addEventListener("submit", (e) => {
    e.preventDefault();
    const f = new FormData(/** @type {HTMLFormElement} */ (tierForm));
    then(() =>
      api("PUT", `/v1/tiers/${f.get("tier")}`, {
        model: String(f.get("model")).trim(),
        profile_id: String(f.get("profile_id")),
        harness: String(f.get("harness")),
        thinking: f.get("thinking") === "on",
      }),
    );
  });
  fillTier(0);

  /**
   * A small button that runs `act`.
   * @param {string} label
   * @param {string} kind
   * @param {() => void} act
   */
  const small = (label, kind, act) => {
    const b = h("button", { type: "button", class: `${kind} small` }, label);
    b.addEventListener("click", act);
    return b;
  };

  const tierRows = TIERS.map((n) => {
    const t = tierOf.get(n);
    return h(
      "tr",
      t ? {} : { class: "removed" },
      h("td", { class: "nowrap" }, `Tier ${n}`),
      h("td", {}, t ? h("code", {}, t.model) : h("span", { class: "quiet" }, "Not set")),
      h("td", {}, t ? (profileName.get(t.profile_id) ?? "A removed provider") : ""),
      h("td", {}, t ? h("code", {}, t.harness) : ""),
      h("td", {}, t ? (t.thinking ? "On" : "Off") : ""),
      h(
        "td",
        { class: "end" },
        sets && profiles.length > 0
          ? h(
              "div",
              { class: "row-actions" },
              small(t ? "Change" : "Set", "secondary", () => {
                fillTier(n);
                tierForm.scrollIntoView({ block: "nearest" });
                /** @type {HTMLInputElement} */ (tierFields.model).focus();
              }),
              t
                ? small("Clear", "danger", () => {
                    if (confirm(`Clear tier ${n}? A run asked of an agent on it is refused until it is set again.`)) then(() => api("PUT", `/v1/tiers/${n}`, null));
                  })
                : null,
            )
          : null,
      ),
    );
  });
  const profileRows = profiles.map((/** @type {any} */ p) =>
    h(
      "tr",
      {},
      h("td", {}, p.name),
      h("td", {}, p.models?.length ? h("code", { title: p.models.join(", ") }, p.models[0]) : h("span", { class: "quiet" }, "None named")),
      h("td", {}, p.kind === "anthropic" ? "Anthropic" : "Compatible"),
      // Every sandbox host its runs go to (RFC 0062), the service first.
      h("td", {}, ...(p.hosts?.length ? p.hosts : [p.service_url]).map((/** @type {string} */ u) => h("code", { class: "clip", title: u }, u))),
      h("td", {}, h("code", {}, p.key_env)),
      h("td", {}, p.upstream ? h("code", {}, p.upstream) : h("span", { class: "quiet" }, "Default")),
      h("td", { class: "nowrap", title: when(p.created_at) }, new Date(p.created_at).toLocaleDateString()),
      h(
        "td",
        { class: "end" },
        sets
          ? small("Change", "secondary", () => {
              fill(p);
              profileForm.scrollIntoView({ block: "nearest" });
              /** @type {HTMLInputElement} */ (fields.name).focus();
            })
          : null,
      ),
    ),
  );
  /**
   * @param {string[]} heads
   * @param {HTMLElement[]} rows
   * @param {string} none
   */
  const table = (heads, rows, none) =>
    rows.length === 0
      ? h("p", { class: "empty" }, none)
      : h("table", {}, h("thead", {}, h("tr", {}, ...heads.map((x) => h("th", {}, x)))), h("tbody", {}, ...rows));

  main.replaceChildren(
    pageHead({ title: "Models", sub: "The providers agents' runs go through, and what each compute tier runs on. An agent names a tier, or a provider and a model." }),
    out,
    h(
      "div",
      { class: "stack" },
      h(
        "div",
        { class: "stack" },
        panel("Compute tiers", { flush: true }, table(["Tier", "Model", "Provider", "Harness", "Thinking", ""], tierRows, "")),
        panel("Model providers", { flush: true, note: String(profiles.length) }, table(["Name", "First model", "Kind", "Service", "Key variable", "Upstream", "Added", ""], profileRows, "No model providers yet. Add one to give agents a model.")),
      ),
      sets
        ? h(
            "div",
            { class: "detail even" },
            profiles.length > 0 ? panel("Set a tier", {}, tierForm) : null,
            h("section", { class: "panel" }, h("div", { class: "panel-head" }, profileTitle), h("div", { class: "panel-body" }, profileForm)),
          )
        : null,
    ),
  );
}
