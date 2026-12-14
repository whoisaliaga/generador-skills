import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import { SuggestPage } from './Suggest';
import { ApiError } from '../api/client';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { suggestFixture } from '../test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

function renderSuggest() {
  return render(
    <I18nProvider initialLang="en">
      <SuggestPage name="rust-cli" />
    </I18nProvider>,
  );
}

beforeEach(() => {
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
});

describe('Suggest page', () => {
  it('lists suggestions with why and a source link, and writes nothing', async () => {
    mocks.runJob.mockResolvedValue(suggestFixture);
    const user = userEvent.setup();
    renderSuggest();
    await user.click(screen.getByRole('button', { name: 'Suggest topics' }));
    expect(await screen.findByText('clap derive macros')).toBeVisible();
    expect(screen.getByText(/derive-based parsing/)).toBeVisible();
    const link = screen.getByRole('link', { name: /docs\.rs/ });
    expect(link).toHaveAttribute('href', 'https://docs.rs/clap/latest/clap/_derive/index.html');
    expect(link).toHaveAttribute('rel', 'noopener noreferrer');
    expect(screen.getByText('Report only: nothing is written.')).toBeVisible();
    expect(mocks.api.saveSkill).not.toHaveBeenCalled();
    expect(mocks.api.applyUpdate).not.toHaveBeenCalled();
  });

  it('explains a missing Tavily key and links to Setup on 503', async () => {
    mocks.runJob.mockRejectedValue(new ApiError('not_configured', 'Tavily key not set', 503));
    const user = userEvent.setup();
    renderSuggest();
    await user.click(screen.getByRole('button', { name: 'Suggest topics' }));
    expect(await screen.findByText('Topic suggestions need a Tavily key.')).toBeVisible();
    expect(screen.getByRole('link', { name: 'Open Setup' })).toHaveAttribute('href', '#/setup');
  });
});
