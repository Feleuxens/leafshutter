/// <reference types="astro/client" />

declare namespace App {
  interface Locals {
    /** The visitor's language: their browser's, or the instance default. */
    lang: import('./i18n').Language;
  }
}
