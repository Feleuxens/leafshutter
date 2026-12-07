// The profile circle at the top right of every public page. Logged out: a
// placeholder icon whose menu offers "Log in", then the legal notice and
// privacy policy when they are set. Logged in: the profile picture
// (or initials), and a menu with the user's name, Upload, My albums, Settings
// and Log out (albums the user may change have their own edit button). A menu button
// with the usual keys: Enter or Space opens it, arrows move, Escape closes.
import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';

import { atLeast, roleOf } from '../../admin/nav';
import { browserApi, csrfHeader, setCsrf } from '../../api/browser';
import { t, type Language, type PublicKey as MessageKey } from '../../i18n/public';
import type { SiteLink } from '../../site';
import { LineIcon } from '../ui/LineIcon';

export interface MenuUser {
  display_name: string;
  role: string;
  avatar?: string | null;
}

interface Props {
  lang: Language;
  user: MenuUser | null;
  /** This page, to come back to after logging in or out. */
  here: string;
  /** The legal notice and privacy policy, shown to visitors who aren't logged in. */
  legal?: SiteLink[];
}

function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  const letters =
    parts.length > 1 ? parts[0][0] + parts[parts.length - 1][0] : (parts[0] ?? '?').slice(0, 2);
  return letters.toUpperCase();
}

export function ProfileMenu({ lang, user, here, legal = [] }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLUListElement>(null);
  const id = useId();

  const items = (): HTMLElement[] =>
    Array.from(menu.current?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? []);

  useEffect(() => {
    if (!open) return;
    items()[0]?.focus();
    const close = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!menu.current?.contains(target) && !button.current?.contains(target)) setOpen(false);
    };
    document.addEventListener('mousedown', close);
    return () => document.removeEventListener('mousedown', close);
  }, [open]);

  function onMenuKey(event: KeyboardEvent) {
    const list = items();
    const index = list.indexOf(document.activeElement as HTMLElement);
    const move = (to: number) => {
      event.preventDefault();
      list[(to + list.length) % list.length]?.focus();
    };
    if (event.key === 'ArrowDown') move(index + 1);
    else if (event.key === 'ArrowUp') move(index - 1);
    else if (event.key === 'Home') move(0);
    else if (event.key === 'End') move(list.length - 1);
    else if (event.key === 'Tab') setOpen(false);
    else if (event.key === 'Escape') {
      event.preventDefault();
      setOpen(false);
      button.current?.focus();
    }
  }

  async function logOut() {
    try {
      await browserApi().POST('/api/v1/auth/sign-out', { params: { header: await csrfHeader() } });
    } finally {
      setCsrf(undefined);
      window.location.assign(here);
    }
  }

  const editor = user ? atLeast(roleOf(user), 'editor') : false;
  const loginHref = `/login?next=${encodeURIComponent(here)}`;
  return (
    <div className="ls-profile">
      <button
        ref={button}
        type="button"
        className="ls-profile-button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={id}
        aria-label={user ? tr('profile.menuFor', { name: user.display_name }) : tr('profile.menu')}
        onClick={() => setOpen((o) => !o)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        {user?.avatar ? (
          <img src={user.avatar} alt="" width={32} height={32} />
        ) : user ? (
          <span className="ls-profile-initials" aria-hidden="true">
            {initials(user.display_name)}
          </span>
        ) : (
          <LineIcon name="user" />
        )}
      </button>
      {open && (
        <ul ref={menu} id={id} className="ls-profile-menu" role="menu" onKeyDown={onMenuKey}>
          {user && (
            <li role="presentation" className="ls-profile-who">
              <strong>{user.display_name}</strong>
              <span>{tr(`admin.role.${user.role}` as MessageKey)}</span>
            </li>
          )}
          {!user && (
            <li role="presentation">
              <a role="menuitem" href={loginHref}>
                {tr('profile.logIn')}
              </a>
            </li>
          )}
          {!user &&
            legal.map((link, index) => (
              <li
                key={link.href}
                role="presentation"
                className={
                  index === 0 ? 'ls-profile-legal ls-profile-legal--first' : 'ls-profile-legal'
                }
              >
                <a
                  role="menuitem"
                  href={link.href}
                  {...(link.external ? { target: '_blank', rel: 'noopener' } : {})}
                >
                  {link.label}
                </a>
              </li>
            ))}
          {editor && (
            <>
              <li role="presentation">
                <a role="menuitem" href="/settings/upload">
                  {tr('admin.nav.upload')}
                </a>
              </li>
              <li role="presentation">
                <a role="menuitem" href="/settings/albums">
                  {tr('profile.myAlbums')}
                </a>
              </li>
            </>
          )}
          {user && (
            <>
              <li role="presentation">
                <a role="menuitem" href="/settings">
                  {tr('admin.label')}
                </a>
              </li>
              <li role="presentation">
                <button role="menuitem" type="button" onClick={() => void logOut()}>
                  {tr('admin.signOut')}
                </button>
              </li>
            </>
          )}
        </ul>
      )}
    </div>
  );
}
