// Runs before every page. Until an owner account exists, every page shows the
// setup instructions instead. Settings pages need a signed-in user.
import { defineMiddleware } from 'astro:middleware';
import { LEAFSHUTTER_API_URL } from 'astro:env/server';

import { apiForVisitor } from './api/client';
import { atLeast, currentItem, NAV, roleOf, safeNext, settingsHome } from './admin/nav';
import { isLanguage, pickLanguage } from './i18n';
import { MAINTENANCE_PATH, maintenanceFor, RETRY_AFTER_SECONDS } from './lib/maintenance';
import { allowsWasm, contentSecurityPolicy, loadsCustomCode } from './lib/custom-code';
import { applyPreview, decodePreview } from './lib/preview';
import { DEFAULT_SITE, siteFor, type SiteInfo } from './site';

const SETUP_PATH = '/setup';
// Everything a page loads comes from this site: scripts, styles, images,
// fonts, and requests. No CDNs, web fonts or trackers can load, even through
// custom CSS. Only public pages widen this, by the origins the admin allowed
// for their snippets and scripts (#82; lib/custom-code.ts).
const STRICT_POLICY = contentSecurityPolicy();
// The uploader hashes files with WebAssembly to skip duplicates.
const UPLOAD_POLICY = contentSecurityPolicy(undefined, { wasm: true });

function secure(response: Response, policy = STRICT_POLICY): Response {
  try {
    response.headers.set('content-security-policy', policy);
    response.headers.set('x-content-type-options', 'nosniff');
    // Pages with a secret in their address (invite and reset links) set
    // a stricter policy themselves.
    if (!response.headers.has('referrer-policy')) {
      response.headers.set('referrer-policy', 'strict-origin-when-cross-origin');
    }
  } catch {
    // Some responses (redirects) have fixed headers; they load nothing.
  }
  return response;
}
const LOGIN_PATH = '/login';

export const onRequest = defineMiddleware(async (context, next) => {
  // Health checks don't depend on the API.
  if (context.url.pathname === '/health') return next();
  let clientAddress: string | undefined;
  try {
    clientAddress = context.clientAddress;
  } catch {
    // Not available for prerendered pages.
  }
  context.locals.requestId ??= crypto.randomUUID().replaceAll('-', '').slice(0, 16);
  const api = apiForVisitor(
    context.request,
    clientAddress,
    LEAFSHUTTER_API_URL,
    fetch,
    context.locals.requestId,
  );
  let setupRequired = false;
  let siteLanguage: string | undefined;
  context.locals.user = null;
  let siteInfo: SiteInfo = DEFAULT_SITE;
  try {
    const [{ data }, site] = await Promise.all([
      api.GET('/api/v1/auth/session', { signal: AbortSignal.timeout(2000) }),
      api.GET('/api/v1/site', { signal: AbortSignal.timeout(2000) }),
    ]);
    if (site.data) siteInfo = site.data;
    setupRequired = data?.setup_required ?? false;
    siteLanguage = data?.site_language;
    context.locals.user = data?.user ?? null;
  } catch {
    // The API is unreachable; pages report that themselves.
  }
  context.locals.lang = pickLanguage(
    context.request.headers.get('accept-language'),
    isLanguage(siteLanguage) ? siteLanguage : 'en',
  );
  // The live preview: unsaved settings, for admins only.
  const preview = decodePreview(context.url.searchParams.get('preview'));
  const role = context.locals.user ? roleOf(context.locals.user) : undefined;
  const admin = role !== undefined && atLeast(role, 'admin');
  if (preview && admin) siteInfo = applyPreview(siteInfo, preview);
  context.locals.site = siteFor(siteInfo, context.locals.lang);

  const onSetupPage = context.url.pathname === SETUP_PATH;
  if (setupRequired && !onSetupPage) {
    return context.redirect(SETUP_PATH, 302);
  }
  if (!setupRequired && onSetupPage) {
    return context.redirect('/', 302);
  }

  const path = context.url.pathname;
  // Maintenance mode (#106): admins and editors see the site with a banner,
  // everyone else the maintenance page with 503, which search engines treat
  // as temporary.
  const maintenance = maintenanceFor(context.locals.site.maintenance && !setupRequired, role, path);
  if (maintenance === 'banner') context.locals.maintenanceBanner = true;
  if (maintenance === 'page') {
    const page = await context.rewrite(MAINTENANCE_PATH);
    const response = new Response(page.body, { status: 503, headers: page.headers });
    response.headers.set('retry-after', String(RETRY_AFTER_SECONDS));
    response.headers.set('cache-control', 'no-store');
    return secure(response);
  }
  const inAdmin = path === '/settings' || path.startsWith('/settings/');
  // Snippets and custom JavaScript (#82): public pages only. Never in the
  // admin's live preview, a frame of the admin area.
  const customCode =
    loadsCustomCode(path) && !inAdmin && !(preview && admin) ? siteInfo.custom_code : undefined;
  context.locals.customCode = customCode;
  const policy = customCode
    ? contentSecurityPolicy(customCode.sources)
    : allowsWasm(path)
      ? UPLOAD_POLICY
      : STRICT_POLICY;
  if (inAdmin && !context.locals.user) {
    const back = encodeURIComponent(path + context.url.search);
    return context.redirect(`${LOGIN_PATH}?next=${back}`, 302);
  }
  if (path === LOGIN_PATH && context.locals.user) {
    return context.redirect(safeNext(context.url.searchParams.get('next')), 302);
  }
  if (inAdmin && role) {
    // Each section's lowest role, from the navigation; the API checks too.
    const section = NAV.find((item) => item.href === currentItem(path));
    if (
      path === '/settings' ||
      path === '/settings/' ||
      (section && !atLeast(role, section.minimum))
    ) {
      return context.redirect(settingsHome(role), 302);
    }
  }
  let response: Response;
  try {
    response = secure(await next(), policy);
  } catch (error) {
    // Details go to the log, with the ID the visitor sees on the page.
    console.error(
      JSON.stringify({
        level: 'error',
        request_id: context.locals.requestId,
        path,
        message: error instanceof Error ? error.message : String(error),
        stack: error instanceof Error ? error.stack : undefined,
      }),
    );
    if (path === '/500') throw error;
    // The API can't be reached: "temporarily unavailable" rather than broken.
    const unreachable = error instanceof TypeError && /fetch failed/i.test(error.message);
    context.locals.errorStatus = unreachable ? 503 : 500;
    // Astro answers its /500 route with 500; keep 503 where it applies.
    const page = await context.rewrite('/500');
    return secure(
      new Response(page.body, { status: context.locals.errorStatus, headers: page.headers }),
      policy,
    );
  }
  // A logged-in visitor's page shows their name and picture: never for a
  // shared cache between them and the site.
  if (context.locals.user && !inAdmin) {
    response.headers.set('cache-control', 'private');
  }
  if (inAdmin || (preview && admin)) {
    // Never indexed, whatever the search engine settings say.
    response.headers.set('x-robots-tag', 'noindex, nofollow');
    response.headers.set('cache-control', 'private, no-store');
  }
  return response;
});
