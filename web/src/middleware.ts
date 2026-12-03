// Runs before every page. Until an owner account exists, every page shows the
// setup instructions instead.
import { defineMiddleware } from 'astro:middleware';
import { LEAFSHUTTER_API_URL } from 'astro:env/server';

import { apiForVisitor } from './api/client';

const SETUP_PATH = '/setup';

export const onRequest = defineMiddleware(async (context, next) => {
  let clientAddress: string | undefined;
  try {
    clientAddress = context.clientAddress;
  } catch {
    // Not available for prerendered pages.
  }
  const api = apiForVisitor(context.request, clientAddress, LEAFSHUTTER_API_URL);
  let setupRequired = false;
  try {
    const { data } = await api.GET('/api/v1/auth/session', {
      signal: AbortSignal.timeout(2000),
    });
    setupRequired = data?.setup_required ?? false;
  } catch {
    // The API is unreachable; pages report that themselves.
  }

  const onSetupPage = context.url.pathname === SETUP_PATH;
  if (setupRequired && !onSetupPage) {
    return context.redirect(SETUP_PATH, 302);
  }
  if (!setupRequired && onSetupPage) {
    return context.redirect('/', 302);
  }
  return next();
});
