import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { I18nProvider } from '../i18n/I18nProvider';
import { HomePage } from './Home';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { setSecret, statusFixture } from '../test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api };
});

function renderHome() {
  return render(
    <I18nProvider initialLang="en">
      <HomePage />
    </I18nProvider>,
  );
}

beforeEach(() => {
  resetApiMocks(mocks.api);
});

describe('Status page', () => {
  it('shows the permission problems the server reports, with the exact fix command', async () => {
    const fix = 'chmod 700 /home/u/.config/skillgen';
    const message =
      'writable by group or others, so another local user could replace your credentials or config.toml; ' +
      `fix: ${fix}`;
    const status = setSecret(
      statusFixture({
        problem_list: [{ code: 'config-dir-writable', message }],
        problems: 1,
      }),
      'LLM_API_KEY',
      24,
    );
    mocks.api.status.mockResolvedValue(status);

    renderHome();

    expect(await screen.findByText('Problems you must fix')).toBeVisible();
    expect(
      screen.getByText(
        'writable by group or others, so another local user could replace your credentials or config.toml;',
      ),
    ).toBeVisible();
    // The fix command is rendered verbatim, as code the user can copy.
    expect(screen.getByText(fix).tagName).toBe('CODE');
    // The checklist item counts them.
    expect(screen.getByText('1')).toBeVisible();
  });

  it('shows no warning block and no problems when the server reports none', async () => {
    mocks.api.status.mockResolvedValue(setSecret(statusFixture(), 'LLM_API_KEY', 24));

    renderHome();

    expect(await screen.findByText('No problems.')).toBeVisible();
    expect(screen.queryByText('Problems you must fix')).toBeNull();
  });
});
