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
    /** Set when the page shows the error page: 500, or 503 when the API is down. */
    errorStatus?: number;
    /** Set when the page shows the bot check instead: the page's address
     * and the link preview of what is behind the check. */
    check?: {
      path: string;
      preview: import('./api/schema').components['schemas']['CheckPreview'] | null;
    };
  }
}
