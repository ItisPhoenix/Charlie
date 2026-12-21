import { useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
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
  /** Called as the menu opens, e.g. to fetch a fresh option list. */
  onOpen?: () => void;
}

interface MenuPosition {
  top?: number;
  bottom?: number;
  right: number;
  minWidth: number;
  maxHeight: number;
  up: boolean;
}

/** Ink select: rounded field with a portaled floating listbox so menus never shift layout or block outside clicks. */
export function Select({ label, hint, value, options, onChange, placeholder = "Choose one", width = 260, ariaLabel, disabled = false, bare = false, onOpen }: InkSelectProps) {
  const [open, setOpen] = useState(false);
  const [menuPos, setMenuPos] = useState<MenuPosition | null>(null);
  const [active, setActive] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const listId = useId();
  const selected = options.find((option) => option.value === value);
  const shown = selected?.label ?? (value || placeholder);

  const measureMenu = (): MenuPosition | null => {
    const button = buttonRef.current;
    if (!button) return null;
    const rect = button.getBoundingClientRect();
    const viewH = window.innerHeight || 720;
    const viewW = window.innerWidth || 900;
    const margin = 8;
    const wanted = Math.min(240, Math.max(1, options.length) * 30 + 10);
    const below = viewH - rect.bottom - margin;
    const above = rect.top - margin;
    const up = below < wanted && above > below;
    const maxHeight = Math.max(80, Math.min(240, up ? above : below));
    const right = Math.max(margin, viewW - rect.right);
    return {
      top: up ? undefined : rect.bottom + 4,
      bottom: up ? viewH - rect.top + 4 : undefined,
      right,
      minWidth: Math.max(120, rect.width),
      maxHeight,
      up,
    };
  };

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: PointerEvent): void => {
      const target = event.target as Node | null;
      if (!target) return;
      if (rootRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onViewportChange = (): void => setOpen(false);
    const onScroll = (event: Event): void => {
      const target = event.target as Node | null;
      if (target && (rootRef.current?.contains(target) || menuRef.current?.contains(target))) return;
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
    onOpen?.();
    setActive(Math.max(0, options.findIndex((option) => option.value === value)));
    setMenuPos(measureMenu());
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

  const menuStyle: CSSProperties | undefined = menuPos
    ? {
        position: "fixed",
        top: menuPos.top,
        bottom: menuPos.bottom,
        right: menuPos.right,
        minWidth: `${menuPos.minWidth}px`,
        maxHeight: `${menuPos.maxHeight}px`,
      }
    : undefined;

  const menu = open ? (
    <div
      ref={menuRef}
      className={`ink-select-menu${menuPos?.up ? " up" : ""}`}
      id={listId}
      role="listbox"
      aria-label={ariaLabel ?? label}
      style={menuStyle}
    >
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
  ) : null;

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
      {menu && typeof document !== "undefined" ? createPortal(menu, document.body) : menu}
    </div>
  );
  return bare ? field : <Row label={label} hint={hint}>{field}</Row>;
}
