// A form the agent asks with. Its HTML is read, never shown: every element is rebuilt from a short list of
// harmless ones, every control becomes one of Yard's own, and what is sent back follows what omp's rpc.md asks of a host.

import { createElement, useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Icon } from "../icons";

type Data = Record<string, string | number | string[]>;

interface Option {
  value: string;
  label: string;
  disabled: boolean;
}

interface Field {
  name: string;
  kind: "radio" | "checks" | "select" | "multi" | "text" | "number";
  options: Option[];
  required: boolean;
  /** Takes an answer of the user's own besides its options. */
  other: boolean;
  /** For text and number: the input's own type and limits. */
  type: string;
  min: number | null;
  max: number | null;
  minLength: number | null;
  maxLength: number | null;
  pattern: string | null;
  label: string;
  /** In a fieldset, which then says what is wrong with it. */
  fenced: boolean;
}

interface Read {
  root: Element;
  fields: Map<string, Field>;
  /** The element that ends a group of options: its "Other" line and its complaint go after it. */
  groupEnd: Map<Element, string>;
  first: Record<string, string | string[]>;
  hidden: Record<string, string>;
}

const TEXT_TYPES = new Set(["text", "email", "url", "tel", "search", "password", "date", "time", "datetime-local", "month", "week", "color", ""]);
const OTHER = "\u0000other";

function limit(el: Element, name: string): number | null {
  const raw = el.getAttribute(name);
  const n = raw === null || raw.trim() === "" ? NaN : Number(raw);
  return Number.isFinite(n) ? n : null;
}

function labelOf(el: Element): string {
  const wrap = el.closest("label");
  const byFor = el.id ? el.ownerDocument.querySelector(`label[for="${CSS.escape(el.id)}"]`) : null;
  const legend = el.closest("fieldset")?.querySelector("legend");
  return (wrap ?? byFor)?.textContent?.trim() || legend?.textContent?.trim() || el.getAttribute("placeholder") || el.getAttribute("name") || "";
}

function read(html: string): Read {
  // A document made by the parser runs nothing and loads nothing.
  const doc = new DOMParser().parseFromString(html, "text/html");
  const root = doc.querySelector("form") ?? doc.body;
  const fields = new Map<string, Field>();
  const first: Record<string, string | string[]> = {};
  const hidden: Record<string, string> = {};
  const lastOption = new Map<string, Element>();

  for (const el of root.querySelectorAll("input, select, textarea")) {
    const name = el.getAttribute("name");
    if (!name) continue;
    const type = el.tagName === "INPUT" ? (el.getAttribute("type") ?? "text").toLowerCase() : el.tagName.toLowerCase();
    const required = el.hasAttribute("required");
    const base = { name, options: [], required, other: false, type, min: null, max: null, minLength: null, maxLength: null, pattern: null, fenced: el.closest("fieldset") !== null };
    if (type === "hidden") {
      hidden[name] = el.getAttribute("value") ?? "";
    } else if (type === "radio" || type === "checkbox") {
      const kind = type === "radio" ? "radio" : "checks";
      const field = fields.get(name) ?? { ...base, kind, label: el.closest("fieldset")?.querySelector("legend")?.textContent?.trim() || name };
      if (field.kind !== kind) continue;
      const value = el.getAttribute("value") ?? "on";
      field.options.push({ value, label: el.closest("label")?.textContent?.trim() || value, disabled: el.hasAttribute("disabled") });
      field.required ||= required;
      fields.set(name, field);
      lastOption.set(name, el);
      if (el.hasAttribute("checked")) first[name] = kind === "radio" ? value : [...((first[name] as string[] | undefined) ?? []), value];
    } else if (type === "select") {
      const options = [...el.querySelectorAll("option")].map((o) => ({ value: o.getAttribute("value") ?? o.textContent?.trim() ?? "", label: o.textContent?.trim() ?? "", disabled: o.hasAttribute("disabled") }));
      const chosen = [...el.querySelectorAll("option[selected]")].map((o) => o.getAttribute("value") ?? o.textContent?.trim() ?? "");
      const multi = el.hasAttribute("multiple");
      fields.set(name, { ...base, kind: multi ? "multi" : "select", options, label: labelOf(el) });
      // A browser shows a single select's first option as chosen; so does this.
      first[name] = multi ? chosen : (chosen[0] ?? options.find((o) => !o.disabled)?.value ?? "");
    } else if (type === "textarea" || type === "number" || type === "range" || TEXT_TYPES.has(type)) {
      const number = type === "number" || type === "range";
      fields.set(name, { ...base, kind: number ? "number" : "text", label: labelOf(el), min: limit(el, "min"), max: limit(el, "max"), minLength: limit(el, "minlength"), maxLength: limit(el, "maxlength"), pattern: el.getAttribute("pattern") });
      // A slider always stands somewhere; without a value, in the middle like a browser's.
      const middle = type === "range" ? String(((limit(el, "min") ?? 0) + (limit(el, "max") ?? 100)) / 2) : "";
      first[name] = type === "textarea" ? (el.textContent ?? "") : (el.getAttribute("value") ?? middle);
    }
  }

  const groupEnd = new Map<Element, string>();
  for (const [name, field] of fields) {
    if (field.kind !== "radio" && field.kind !== "checks") continue;
    // Two options or more take a free answer, unless the form already offers one.
    field.other = field.options.length >= 2 && !field.options.some((o) => o.label.toLowerCase() === "other");
    const last = lastOption.get(name);
    if (last) groupEnd.set(last.closest("label") ?? last, name);
    if (field.kind === "checks") first[name] ??= [];
  }
  return { root, fields, groupEnd, first, hidden };
}

/** What stands in the way of sending, by field. */
function problems(form: Read, values: Record<string, string | string[]>, others: Record<string, string>): Record<string, string> {
  const bad: Record<string, string> = {};
  for (const [name, f] of form.fields) {
    const v = values[name];
    const other = (others[name] ?? "").trim();
    if (f.kind === "radio") {
      if (v === OTHER && !other) bad[name] = "Say what, or pick one of the others.";
      else if (f.required && !v) bad[name] = "Pick one.";
    } else if (f.kind === "checks" || f.kind === "multi") {
      const picked = (v as string[]).filter((x) => x !== OTHER || other);
      if (f.required && !picked.length) bad[name] = "Pick at least one.";
    } else if (f.kind === "select") {
      if (f.required && !v) bad[name] = "Pick one.";
    } else {
      const text = (v as string) ?? "";
      if (!text.trim()) {
        if (f.required) bad[name] = "This is needed.";
        continue;
      }
      if (f.kind === "number") {
        const n = Number(text);
        if (!Number.isFinite(n)) bad[name] = "A number is needed.";
        else if (f.min !== null && n < f.min) bad[name] = `At least ${f.min}.`;
        else if (f.max !== null && n > f.max) bad[name] = `At most ${f.max}.`;
        continue;
      }
      if (f.minLength !== null && text.length < f.minLength) bad[name] = `At least ${f.minLength} characters.`;
      else if (f.maxLength !== null && text.length > f.maxLength) bad[name] = `At most ${f.maxLength} characters.`;
      else if (f.type === "email" && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(text)) bad[name] = "An e-mail address is needed.";
      else if (f.type === "url" && !URL.canParse(text)) bad[name] = "A web address is needed.";
      else if (f.pattern) {
        try {
          if (!new RegExp(`^(?:${f.pattern})$`, "v").test(text)) bad[name] = "This does not have the form asked for.";
        } catch {
          // A pattern that is no pattern asks for nothing.
        }
      }
    }
  }
  return bad;
}

/** The answers as an HTML form would submit them, in the shapes omp takes. */
function collect(form: Read, values: Record<string, string | string[]>, others: Record<string, string>): Data {
  const data: Data = {};
  for (const [name, value] of Object.entries(form.hidden)) if (!form.fields.has(name)) data[name] = value;
  for (const [name, f] of form.fields) {
    const v = values[name];
    const other = (others[name] ?? "").trim();
    if (f.kind === "radio") {
      if (v === OTHER) data[name] = other;
      else if (v) data[name] = v as string;
    } else if (f.kind === "checks" || f.kind === "multi") {
      const picked = (v as string[]).flatMap((x) => (x === OTHER ? (other ? [other] : []) : [x]));
      // One option alone answers as a single value, like a lone checkbox.
      if (f.options.length >= 2) data[name] = picked;
      else if (picked[0] !== undefined) data[name] = picked[0];
    } else if (f.kind === "select") {
      if (v) data[name] = v as string;
    } else if (f.kind === "number") {
      if ((v as string).trim()) data[name] = Number(v);
    } else {
      data[name] = v as string;
    }
  }
  return data;
}

/** Elements a form may be laid out with. Anything else gives only its text. */
const PLAIN: Record<string, string> = { p: "p", div: "div", span: "span", strong: "strong", b: "strong", em: "em", i: "em", code: "code", small: "small", ul: "ul", ol: "ol", li: "li", h1: "h4", h2: "h4", h3: "h4", h4: "h4", h5: "h4", h6: "h4", legend: "legend", fieldset: "fieldset", section: "div", u: "span", s: "s", sub: "sub", sup: "sup", blockquote: "blockquote", pre: "pre", dl: "dl", dt: "dt", dd: "dd", table: "table", thead: "thead", tbody: "tbody", tr: "tr", th: "th", td: "td" };
const DROPPED = new Set(["script", "style", "iframe", "object", "embed", "img", "svg", "video", "audio", "link", "meta", "button", "template", "noscript", "option", "datalist"]);

interface FormViewProps {
  html: string;
  onSubmit(data: Data): void;
  onCancel(): void;
}

export function FormView({ html, onSubmit, onCancel }: FormViewProps) {
  const form = useMemo(() => read(html), [html]);
  const [values, setValues] = useState(form.first);
  const [others, setOthers] = useState<Record<string, string>>({});
  const [bad, setBad] = useState<Record<string, string>>({});
  const uid = useId();
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => ref.current?.querySelector<HTMLElement>("input, select, textarea")?.focus(), []);
  /** The form's own ids, made unique in this window. */
  const idOf = (el: Element): string | undefined => (el.id ? `${uid}-${el.id}` : undefined);
  const errorId = (name: string): string => `${uid}-bad-${name}`;

  const set = (name: string, value: string | string[]): void => {
    setValues((v) => ({ ...v, [name]: value }));
    setBad(({ [name]: _fixed, ...rest }) => rest);
  };
  const toggle = (name: string, value: string, on: boolean): void => {
    const was = (values[name] as string[] | undefined) ?? [];
    set(name, on ? [...was, value] : was.filter((x) => x !== value));
  };

  const submit = (e: FormEvent): void => {
    e.preventDefault();
    const found = problems(form, values, others);
    setBad(found);
    const firstBad = Object.keys(found)[0];
    if (firstBad === undefined) onSubmit(collect(form, values, others));
    else ref.current?.querySelector<HTMLElement>(`[name="${CSS.escape(firstBad)}"]`)?.focus();
  };

  const complaint = (name: string): ReactNode =>
    bad[name] && (
      <span className="f-bad" id={errorId(name)} role="alert">
        {bad[name]}
      </span>
    );

  const otherLine = (name: string, key: string): ReactNode => {
    const f = form.fields.get(name)!;
    const picked = f.kind === "radio" ? values[name] === OTHER : (values[name] as string[]).includes(OTHER);
    return (
      <label className="f-opt f-other" key={key}>
        <input type={f.kind === "radio" ? "radio" : "checkbox"} name={name} checked={picked} onChange={(e) => (f.kind === "radio" ? set(name, OTHER) : toggle(name, OTHER, e.target.checked))} />
        <span>Other</span>
        <input
          type="text"
          className="text"
          aria-label={`${f.label}: your own answer`}
          placeholder="Your own answer"
          value={others[name] ?? ""}
          onChange={(e) => {
            setOthers((o) => ({ ...o, [name]: e.target.value }));
            if (!picked) f.kind === "radio" ? set(name, OTHER) : toggle(name, OTHER, true);
          }}
        />
      </label>
    );
  };

  const control = (el: Element, key: string): ReactNode => {
    const name = el.getAttribute("name") ?? "";
    const f = form.fields.get(name);
    const type = el.tagName === "INPUT" ? (el.getAttribute("type") ?? "text").toLowerCase() : el.tagName.toLowerCase();
    if (!f || type === "hidden" || type === "submit" || type === "reset" || type === "button" || type === "image" || type === "file") return null;
    const disabled = el.hasAttribute("disabled");
    const common = { id: idOf(el), name, disabled, "aria-invalid": bad[name] ? true : undefined, "aria-describedby": bad[name] ? errorId(name) : undefined } as const;
    if (type === "radio") {
      const value = el.getAttribute("value") ?? "on";
      return <input key={key} {...common} type="radio" value={value} checked={values[name] === value} onChange={() => set(name, value)} />;
    }
    if (type === "checkbox") {
      const value = el.getAttribute("value") ?? "on";
      return <input key={key} {...common} type="checkbox" value={value} checked={(values[name] as string[]).includes(value)} onChange={(e) => toggle(name, value, e.target.checked)} />;
    }
    if (type === "select") {
      const multi = f.kind === "multi";
      return (
        <span className="f-field" key={key}>
          <span className={multi ? "choice multi" : "choice"}>
            <select {...common} multiple={multi} value={values[name]} aria-label={f.label} onChange={(e) => set(name, multi ? [...e.target.selectedOptions].map((o) => o.value) : e.target.value)}>
              {f.options.map((o, i) => (
                <option key={i} value={o.value} disabled={o.disabled}>
                  {o.label}
                </option>
              ))}
            </select>
            {!multi && <Icon name="chevron-down" />}
          </span>
          {complaint(name)}
        </span>
      );
    }
    const text = (values[name] as string) ?? "";
    const placeholder = el.getAttribute("placeholder") ?? undefined;
    if (type === "textarea") {
      return (
        <span className="f-field" key={key}>
          <textarea {...common} className="text area" rows={3} placeholder={placeholder} aria-label={f.label} value={text} onChange={(e) => set(name, e.target.value)} />
          {complaint(name)}
        </span>
      );
    }
    if (type === "range") {
      return (
        <span className="f-field slider" key={key}>
          <input {...common} type="range" min={f.min ?? 0} max={f.max ?? 100} step={el.getAttribute("step") ?? undefined} aria-label={f.label} value={text} onChange={(e) => set(name, e.target.value)} />
          <output>{text}</output>
        </span>
      );
    }
    return (
      <span className="f-field" key={key}>
        <input {...common} className="text" type={f.kind === "number" ? "text" : type || "text"} inputMode={f.kind === "number" ? "decimal" : undefined} placeholder={placeholder} aria-label={f.label} value={text} onChange={(e) => set(name, e.target.value)} />
        {complaint(name)}
      </span>
    );
  };

  const walk = (node: Node, key: string): ReactNode => {
    if (node.nodeType === Node.TEXT_NODE) return node.textContent;
    if (!(node instanceof Element)) return null;
    const tag = node.tagName.toLowerCase();
    if (DROPPED.has(tag)) return null;
    let out: ReactNode;
    if (tag === "input" || tag === "select" || tag === "textarea") {
      out = control(node, key);
    } else {
      const kids = [...node.childNodes].map((child, i) => walk(child, `${key}.${i}`));
      if (tag === "br") out = <br key={key} />;
      else if (tag === "hr") out = <hr key={key} />;
      else if (tag === "label") {
        const holds = node.querySelector("input[type=radio], input[type=checkbox]");
        const target = node.getAttribute("for");
        out = (
          <label key={key} className={holds ? "f-opt" : "f-label"} htmlFor={target ? `${uid}-${target}` : undefined}>
            {kids}
          </label>
        );
      } else if (tag === "fieldset") {
        const group = [...form.fields.values()].find((f) => f.fenced && (f.kind === "radio" || f.kind === "checks") && node.querySelector(`[name="${CSS.escape(f.name)}"]`));
        out = (
          <fieldset key={key} className="f-set" aria-invalid={group && bad[group.name] ? true : undefined}>
            {kids}
            {group && complaint(group.name)}
          </fieldset>
        );
      } else {
        // A tag named like something every object has ("constructor") must not find it.
        const Tag = Object.hasOwn(PLAIN, tag) ? PLAIN[tag] : undefined;
        out = Tag ? createElement(Tag, { key }, kids) : kids;
      }
    }
    const ends = form.groupEnd.get(node);
    const group = ends === undefined ? undefined : form.fields.get(ends);
    if (!group) return out;
    return [out, group.other && otherLine(group.name, `${key}.other`), !group.fenced && <span key={`${key}.bad`}>{complaint(group.name)}</span>];
  };

  return (
    <form ref={ref} className="ask-form" noValidate onSubmit={submit}>
      <div className="ask-form-body">{[...form.root.childNodes].map((child, i) => walk(child, String(i)))}</div>
      <div className="ask-acts">
        <button type="button" className="btn ghost small" onClick={onCancel}>
          Skip
        </button>
        <button type="submit" className="btn primary small">
          Send answer
        </button>
      </div>
    </form>
  );
}
