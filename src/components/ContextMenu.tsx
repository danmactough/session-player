import { useEffect, useLayoutEffect, useRef, useState } from "react";

export interface ContextMenuItem {
  label: string;
  /** A tooltip, for what the label leaves unsaid. */
  title?: string;
  choose: () => void;
}

interface Props {
  /** Where the click that opened the menu landed, in window coordinates. */
  x: number;
  y: number;
  /** Names the menu for assistive technology. */
  label: string;
  items: ContextMenuItem[];
  onClose: () => void;
}

/**
 * The menu a right-click opens, in the style of the other menus. It closes on
 * a click, a scroll, Esc, or choosing an item.
 */
export function ContextMenu({ x, y, label, items, onClose }: Props) {
  const ref = useRef<HTMLUListElement>(null);
  // Opened beside the window's bottom or right edge, the menu moves back inside it.
  const [at, setAt] = useState({ x, y });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const inside = {
      x: Math.min(x, Math.max(0, window.innerWidth - el.offsetWidth - 4)),
      y: Math.min(y, Math.max(0, window.innerHeight - el.offsetHeight - 4)),
    };
    if (inside.x !== x || inside.y !== y) setAt(inside);
  }, [x, y]);

  useEffect(() => {
    // Captured and stopped, so Esc closes the menu alone, not the things behind it too.
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("click", onClose);
    window.addEventListener("scroll", onClose, true);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("click", onClose);
      window.removeEventListener("scroll", onClose, true);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [onClose]);

  return (
    <ul
      ref={ref}
      className="menu-list context-menu"
      role="menu"
      aria-label={label}
      style={{ left: at.x, top: at.y }}
      // A click inside the menu is neither a click on the list behind it nor one that closes the menu.
      onClick={(e) => e.stopPropagation()}
    >
      {items.map((item) => (
        <li
          key={item.label}
          role="menuitem"
          tabIndex={0}
          title={item.title}
          onClick={() => {
            onClose();
            item.choose();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              onClose();
              item.choose();
            }
          }}
        >
          {item.label}
        </li>
      ))}
    </ul>
  );
}
