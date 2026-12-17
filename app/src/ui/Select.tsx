import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import "./Select.css";

export type SelectOption = { value: string; label: string; disabled?: boolean };

export type SelectProps = {
  value: string;
  options: readonly SelectOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  ariaLabel?: string;
  disabled?: boolean;
  className?: string;
};

/** A compact, softly rounded select with a themed option menu; native select popups follow the OS instead. */
export function Select({ value, options, onChange, placeholder = "Choose one", ariaLabel, disabled = false, className = "" }: SelectProps) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [placement, setPlacement] = useState<"bottom" | "top">("bottom");
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listId = useId();
  const selected = options.find((option) => option.value === value) ?? null;

  const openMenu = (): void => {
    if (disabled) return;
    const rect = triggerRef.current?.getBoundingClientRect();
    if (rect) {
      const below = window.innerHeight - rect.bottom;
      setPlacement(below >= 220 || below >= rect.top ? "bottom" : "top");
    }
    const chosen = options.findIndex((option) => !option.disabled && option.value === value);
    const firstEnabled = options.findIndex((option) => !option.disabled);
    setActive(chosen >= 0 ? chosen : Math.max(0, firstEnabled));
    setOpen(true);
  };

  const close = (focusTrigger: boolean): void => {
    setOpen(false);
    if (focusTrigger) triggerRef.current?.focus();
  };

  const choose = (option: SelectOption): void => {
    if (option.disabled) return;
    onChange(option.value);
    close(true);
  };

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent): void => {
      const root = rootRef.current;
      const target = event.target as Node | null;
      if (root && target && typeof target.nodeType === "number" && !root.contains(target)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open]);

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>): void => {
    if (disabled) return;
    const enabled = options.flatMap((option, index) => (option.disabled ? [] : [index]));
    if (!open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        openMenu();
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close(true);
      return;
    }
    if (event.key === "Tab") {
      setOpen(false);
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (enabled.length === 0) return;
      const position = enabled.indexOf(active);
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive(enabled[(position + step + enabled.length) % enabled.length] ?? enabled[0]);
      return;
    }
    if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      if (enabled.length > 0) setActive(event.key === "Home" ? enabled[0] : enabled.at(-1) ?? enabled[0]);
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const option = options.at(active);
      if (option) choose(option);
    }
  };

  return (
    <div ref={rootRef} className={`ui-select${open ? " open" : ""}${className ? ` ${className}` : ""}`}>
      <button
        ref={triggerRef}
        type="button"
        className="ui-select-trigger"
        role="combobox"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && options[active] ? `${listId}-${active}` : undefined}
        aria-label={ariaLabel}
        disabled={disabled}
        onClick={() => (open ? close(true) : openMenu())}
        onKeyDown={onKeyDown}
      >
        <span className={selected ? "ui-select-value" : "ui-select-value placeholder"}>{selected ? selected.label : placeholder}</span>
        <svg className="ui-select-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
          <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {open && (
        <div className="ui-select-menu" id={listId} role="listbox" aria-label={ariaLabel} data-placement={placement}>
          {options.length === 0 ? (
            <div className="ui-select-empty">{placeholder}</div>
          ) : (
            options.map((option, index) => {
              const on = option.value === value;
              return (
                <button
                  key={option.value}
                  id={`${listId}-${index}`}
                  type="button"
                  role="option"
                  aria-selected={on}
                  aria-disabled={option.disabled ? true : undefined}
                  className={`ui-select-option${on ? " selected" : ""}${index === active ? " active" : ""}${option.disabled ? " disabled" : ""}`}
                  onMouseDown={(event) => event.preventDefault()}
                  onMouseEnter={() => !option.disabled && setActive(index)}
                  onClick={() => choose(option)}
                >
                  <span className="ui-select-check" aria-hidden="true">
                    {on ? (
                      <svg viewBox="0 0 16 16" width="12" height="12">
                        <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                      </svg>
                    ) : null}
                  </span>
                  <span className="ui-select-label">{option.label}</span>
                </button>
              );
            })
          )}
        </div>
      )}
    </div>
  );
}
