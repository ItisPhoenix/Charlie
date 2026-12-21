import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { CHEVRON_ICON } from "./icons";
import { Row } from "./Row";

interface SelectOption {
  value: string;
  label: string;
  group?: string;
}

interface InkSelectProps {
  label: string;
  hint?: string;
  value: string;
  options: readonly SelectOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  width?: number | string;
  ariaLabel?: string;
  disabled?: boolean;
  /** Draw only the field, for rows that also carry a separate refresh button. */
  bare?: boolean;
}

/** Ink select: the same rounded field as the mockup, with a soft listbox for keyboard and pointer use. */
export function Select({ label, hint, value, options, onChange, placeholder = "Choose one", width = 260, ariaLabel, disabled = false, bare = false }: InkSelectProps) {
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const [active, setActive] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const listId = useId();
  const selected = options.find((option) => option.value === value);
  const shown = selected?.label ?? (value || placeholder);

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: PointerEvent): void => {
      const target = event.target as Node | null;
      if (rootRef.current && target && !rootRef.current.contains(target)) setOpen(false);
    };
    const onViewportChange = (): void => setOpen(false);
    const onScroll = (event: Event): void => {
      const target = event.target;
      if (rootRef.current && target && rootRef.current.contains(target as Node)) return;
      setOpen(false);
    };
    document.addEventListener("pointerdown", onPointer);
    window.addEventListener("resize", onViewportChange);
    document.addEventListener("scroll", onScroll, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("resize", onViewportChange);
      document.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  const openMenu = (): void => {
    if (disabled) return;
    const button = buttonRef.current;
    if (button) {
      const rect = button.getBoundingClientRect();
      let top = 0;
      let bottom = window.innerHeight;
      for (let node = button.parentElement; node; node = node.parentElement) {
        const overflow = window.getComputedStyle?.(node).overflowY ?? "";
        if (/(auto|scroll|hidden|clip)/.test(overflow)) {
          const bounds = node.getBoundingClientRect();
          top = Math.max(top, bounds.top);
          bottom = Math.min(bottom, bounds.bottom);
        }
      }
      const menuHeight = Math.min(240, Math.max(1, options.length) * 30 + 10);
      const below = bottom - rect.bottom;
      const above = rect.top - top;
      setUp(below < menuHeight + 8 && above > below);
    }
    setActive(Math.max(0, options.findIndex((option) => option.value === value)));
    setOpen(true);
  };
  const choose = (next: SelectOption): void => {
    onChange(next.value);
    setOpen(false);
    buttonRef.current?.focus();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (disabled) return;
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
      setOpen(false);
      buttonRef.current?.focus();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (options.length > 0) {
        const step = event.key === "ArrowDown" ? 1 : -1;
        setActive((current) => (Math.max(0, current) + step + options.length) % options.length);
      }
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const picked = options[active];
      if (picked) choose(picked);
    } else if (event.key === "Tab") {
      setOpen(false);
    }
  };

  const style = { width: typeof width === "number" ? `${width}px` : width };
  const field = (
    <div ref={rootRef} className="ink-select" style={style} onKeyDown={onKeyDown}>
        <button
          ref={buttonRef}
          type="button"
          className="ink-select-trigger"
          aria-label={ariaLabel ?? label}
          aria-haspopup="listbox"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          aria-activedescendant={open && options[active] ? `${listId}-${active}` : undefined}
          disabled={disabled}
          onClick={() => (open ? setOpen(false) : openMenu())}
        >
          <span>{shown}</span>
          {CHEVRON_ICON}
        </button>
        {open && (
          <div className={`ink-select-menu${up ? " up" : ""}`} id={listId} role="listbox" aria-label={ariaLabel ?? label}>
            {options.length === 0 ? (
              <div className="ink-select-empty">{placeholder}</div>
            ) : (
              options.map((option, index) => {
                const previousGroup = index > 0 ? options[index - 1]?.group : undefined;
                const showGroup = option.group && option.group !== previousGroup;
                return (
                  <div key={option.value} className="ink-select-item">
                    {showGroup && <div className="ink-select-group" role="presentation">{option.group}</div>}
                    <button
                      id={`${listId}-${index}`}
                      type="button"
                      role="option"
                      aria-selected={option.value === value}
                      className={`ink-select-option${option.value === value ? " selected" : ""}${index === active ? " active" : ""}`}
                      onMouseDown={(event) => event.preventDefault()}
                      onMouseEnter={() => setActive(index)}
                      onClick={() => choose(option)}
                    >
                      {option.label}
                    </button>
                  </div>
                );
              })
            )}
          </div>
        )}
    </div>
  );
  return bare ? field : <Row label={label} hint={hint}>{field}</Row>;
}
