/// <reference types="astro/client" />

declare namespace App {
  interface Locals {
    /** The visitor's language: their browser's, or the instance default. */
    lang: import('./i18n').Language;
    /** The signed-in user, if any. */
    user: import('./api/schema').components['schemas']['UserInfo'] | null;
    /** The site's identity, texts and links in the visitor's language. */
    site: import('./site').Site;
    /** Identifies this page view in the logs of the web app and the API. */
    requestId: string;
    /** Maintenance mode is on and the signed-in user sees the site anyway:
     * pages show a banner saying so. */
    maintenanceBanner?: boolean;
    /** Snippets and custom JavaScript, set for public pages only (#82). */
    customCode?: import('./lib/custom-code').CustomCode;
    /** Set when the page shows the error page: 500, or 503 when the API is down. */
    errorStatus?: number;
    /** Set when the page shows the bot check instead: the page's address
     * and the link preview of what is behind the check. */
    check?: {
      path: string;
      preview: import('./api/schema').components['schemas']['CheckPreview'] | null;
    };
    /** Set when the page asks for an album's password instead: the page's
     * address, the album (short ID and the secret from its URL) and the
     * title its link preview shows. */
    password?: {
      path: string;
      album: string;
      secret?: string;
      title: string | null;
    };
  }
}
