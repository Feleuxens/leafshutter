/// <reference types="astro/client" />

declare namespace App {
  interface Locals {
    /** The visitor's language: their browser's, or the instance default. */
    lang: import('./i18n').Language;
    /** The signed-in user, if any. */
    user: import('./api/schema').components['schemas']['UserInfo'] | null;
    /** The site's identity, texts and links in the visitor's language. */
    site: import('./site').Site;
  }
}
