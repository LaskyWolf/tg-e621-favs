import { useEffect, useId, useRef, useState } from "react";

interface Props<T extends string> {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (value: T) => void;
}

/** A list of choices that opens out of its button, in the accent colour. Arrow keys move, Enter picks, Escape closes. */
export default function Dropdown<T extends string>({ label, value, options, onChange }: Props<T>) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const id = useId();
  const selected = Math.max(0, options.findIndex(([option]) => option === value));

  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  const show = () => {
    setActive(selected);
    setOpen(true);
  };
  const pick = (option: T) => {
    setOpen(false);
    onChange(option);
  };
  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "Escape") setOpen(false);
    else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) return show();
      setActive((i) => (i + (event.key === "ArrowDown" ? 1 : options.length - 1)) % options.length);
    } else if (event.key === "Enter" && open) {
      event.preventDefault();
      pick(options[active][0]);
    }
  };

  return (
    <div className={`dd${open ? " dd-open" : ""}`} ref={root}>
      <button type="button" className="dd-button" aria-haspopup="listbox" aria-expanded={open}
              aria-controls={`${id}-list`} onKeyDown={onKeyDown} aria-label={`${label}: ${options[selected][1]}`}
              onClick={() => (open ? setOpen(false) : show())}>
        <span>{options[selected][1]}</span>
        <svg viewBox="0 0 12 8" width="10" height="7" aria-hidden="true"><path d="M1 1.500l5 5 5-5" fill="none" stroke="currentColor" strokeWidth="1.800" strokeLinecap="round" strokeLinejoin="round" /></svg>
      </button>
      {open && (
        <div className="dd-list" id={`${id}-list`} role="listbox" aria-label={label}>
          {options.map(([option, text], i) => (
            <button type="button" key={option} role="option" tabIndex={-1} aria-selected={option === value}
                    data-active={i === active || undefined} onPointerEnter={() => setActive(i)} onClick={() => pick(option)}>
              {text}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
