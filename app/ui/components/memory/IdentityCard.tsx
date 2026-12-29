// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { GearSix, Info, Sparkle, User } from "@phosphor-icons/react";
import { getProfile } from "../../lib/tauri";
import ProfileAvatar from "./ProfileAvatar";
import { UpdateAction, UpdateMark, useUpdateLabel } from "./appUpdateMark";
import { AskAiDialog } from "./askAi/AskAiDialog";
import "./IdentityCard.css";

interface IdentityCardProps {
  compact?: boolean;
  onOpenDetail: (entityId: string) => void;
  onOpenSettings?: () => void;
  onOpenAbout?: () => void;
  /** Lets "What your AI can do" send the user to connect a tool. */
  onConnectTool?: () => void;
}

export default function IdentityCard({ compact = true, onOpenDetail, onOpenSettings, onOpenAbout, onConnectTool }: IdentityCardProps) {
  const { t } = useTranslation();
  const [menuOpen, setMenuOpen] = useState(false);
  const [keyboardNavigation, setKeyboardNavigation] = useState(false);
  // "What your AI can do" lives here rather than as its own footer row: new
  // users reach it from the getting-started checklist and the hints that show
  // when a command fits, and anyone can look it up again from this menu.
  const [askAiOpen, setAskAiOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const { data: profile } = useQuery({ queryKey: ["profile"], queryFn: getProfile });
  const displayName = profile?.display_name || profile?.name || "";
  const labelText = displayName || t("identityCard.account");
  const updateLabel = useUpdateLabel();
  const menuLabel = displayName
    ? t("identityCard.namedAccountMenu", { name: displayName })
    : t("identityCard.accountMenu");
  const triggerLabel = updateLabel ? `${menuLabel}, ${updateLabel}` : menuLabel;
  const glyph = displayName
    ? <ProfileAvatar avatarPath={profile?.avatar_path} displayName={displayName} size={compact ? 32 : 24} fontSize={compact ? 13 : 10} tone="muted" />
    : <User />;
  const glyphClass = displayName
    ? compact ? "identity-glyph" : "notes-navigation-glyph identity-account-slot identity-glyph"
    : "notes-navigation-glyph identity-glyph";

  useEffect(() => {
    if (!menuOpen) return;
    menuRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const closeOutside = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    document.addEventListener("pointerdown", closeOutside);
    return () => document.removeEventListener("pointerdown", closeOutside);
  }, [menuOpen]);

  return (
    <div
      className="identity-rail-anchor"
      data-sidebar-escape-scope={menuOpen ? "true" : undefined}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !menuOpen) return;
        event.preventDefault();
        event.stopPropagation();
        setMenuOpen(false);
        triggerRef.current?.focus();
      }}
      ref={rootRef}
    >
      <button
        aria-label={triggerLabel}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        className={`${compact ? "notes-rail-button" : "notes-primary-link"} identity-menu-trigger`}
        onClick={(event) => {
          // Virtual/keyboard activation has no pointer click count.
          setKeyboardNavigation(event.detail === 0);
          setMenuOpen((open) => !open);
        }}
        ref={triggerRef}
        title={labelText}
        type="button"
      >
        <span aria-hidden={displayName && compact ? undefined : "true"} className={glyphClass}>
          {glyph}
          <UpdateMark />
        </span>
        {!compact && <span>{labelText}</span>}
      </button>
      {menuOpen && (
        <div
          aria-label={menuLabel}
          className="identity-rail-menu"
          data-keyboard-navigation={keyboardNavigation ? "true" : "false"}
          onKeyDown={(event) => {
            setKeyboardNavigation(true);
            if (event.key === "Tab") {
              setMenuOpen(false);
              return;
            }
            if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
            event.preventDefault();
            const items = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
            const current = items.indexOf(document.activeElement as HTMLButtonElement);
            const next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1
              : (current + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
            items[next]?.focus();
          }}
          ref={menuRef}
          role="menu"
        >
          <UpdateAction className="identity-menu-item" role="menuitem" onPressed={() => setMenuOpen(false)} />
          <button
            className="identity-menu-item"
            data-testid="identity-ask-ai"
            onClick={() => { setMenuOpen(false); setAskAiOpen(true); }}
            role="menuitem"
            type="button"
          >
            <span aria-hidden="true" className="notes-navigation-glyph"><Sparkle /></span>
            {t("askAi.entry")}
          </button>
          <button
            className="identity-menu-item"
            onClick={() => {
              setMenuOpen(false);
              if (onOpenSettings) onOpenSettings();
              else onOpenDetail("__create_profile__");
            }}
            role="menuitem"
            type="button"
          >
            <span aria-hidden="true" className="notes-navigation-glyph"><GearSix /></span>
            {t("identityCard.settings")}
          </button>
          <button
            className="identity-menu-item"
            onClick={() => { setMenuOpen(false); onOpenAbout?.(); }}
            role="menuitem"
            type="button"
          >
            <span aria-hidden="true" className="notes-navigation-glyph"><Info /></span>
            {t("identityCard.aboutWenlan")}
          </button>
        </div>
      )}
      {askAiOpen ? (
        <AskAiDialog
          onClose={() => {
            setAskAiOpen(false);
            triggerRef.current?.focus();
          }}
          onConnectTool={onConnectTool && (() => {
            setAskAiOpen(false);
            onConnectTool();
          })}
        />
      ) : null}
    </div>
  );
}
