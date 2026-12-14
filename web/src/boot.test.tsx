import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import { I18nProvider } from './i18n/I18nProvider';
import { App } from './App';
import { bootSession, currentToken, setToken } from './api/client';
import { resetApiMocks, type ApiMocks } from './test/apiMock';
import { SECRET_VALUE, TOKEN, statusFixture } from './test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('./api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

beforeEach(() => {
  setToken(null);
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
  mocks.api.status.mockResolvedValue(statusFixture());
  window.history.replaceState(null, '', '/');
  window.location.hash = `#token=${TOKEN}`;
});

describe('boot', () => {
  it('keeps the token in memory, cleans the address bar and never stores it', async () => {
    const localSet = vi.spyOn(Storage.prototype, 'setItem');
    const localSetItem = vi.spyOn(window.localStorage, 'setItem');
    const sessionSetItem = vi.spyOn(window.sessionStorage, 'setItem');
    expect(bootSession(window)).toBe(TOKEN);
    expect(window.location.hash).toBe('#/');
    expect(currentToken()).toBe(TOKEN);

    render(
      <I18nProvider initialLang="en">
        <App />
      </I18nProvider>,
    );
    expect(await screen.findByText('Readiness checklist')).toBeVisible();
    await waitFor(() => expect(mocks.api.status).toHaveBeenCalledTimes(1));

    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
    expect(document.cookie).toBe('');
    for (const spy of [localSet, localSetItem, sessionSetItem]) {
      expect(spy).not.toHaveBeenCalled();
    }
    expect(document.body.textContent).not.toContain(TOKEN);
    expect(document.body.textContent).not.toContain(SECRET_VALUE);
    expect(window.location.href).not.toContain(TOKEN);
  });

  it('shows the printed-link screen when the server answers 401', async () => {
    const { ApiError } = await import('./api/client');
    mocks.api.status.mockRejectedValue(new ApiError('unauthorized', 'unauthorized', 401));
    bootSession(window);
    render(
      <I18nProvider initialLang="en">
        <App />
      </I18nProvider>,
    );
    expect(await screen.findByText('Open the link printed by skillgen serve')).toBeVisible();
  });
});
