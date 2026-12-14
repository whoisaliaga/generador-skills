import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import { SetupPage } from './Setup';
import { ApiError } from '../api/client';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { SECRET_VALUE, setSecret, statusFixture } from '../test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

function renderSetup() {
  return render(
    <I18nProvider initialLang="en">
      <SetupPage />
    </I18nProvider>,
  );
}

beforeEach(() => {
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
  mocks.api.status.mockResolvedValue(statusFixture());
  mocks.api.saveSettings.mockResolvedValue({
    ...statusFixture().settings,
    provider: statusFixture().provider,
  });
  mocks.api.saveSecret.mockResolvedValue({ name: 'TAVILY_API_KEY', status: 'set', length: 22 });
  mocks.api.removeSecret.mockResolvedValue({ name: 'TAVILY_API_KEY', status: 'unset' });
});

describe('Setup page', () => {
  it('explains why each tool is used, where to get the key and the current status', async () => {
    renderSetup();
    expect(await screen.findByText('Lets skillgen ask an AI to write and revise skills.')).toBeVisible();
    expect(screen.getByText('From your Tavily dashboard after signing up.')).toBeVisible();
    expect(screen.getAllByText('not set').length).toBeGreaterThan(0);
    expect(screen.getByText('An OpenAI-compatible gateway; you pay per use with an API key.')).toBeVisible();
    expect(screen.getByText('required')).toBeVisible();
  });

  it('saves a secret, clears the field and never renders the value again', async () => {
    const setItem = vi.spyOn(Storage.prototype, 'setItem');
    const user = userEvent.setup();
    renderSetup();
    const card = await screen.findByRole('group', { name: 'TAVILY_API_KEY' });
    const input = screen.getByLabelText('Value for TAVILY_API_KEY') as HTMLInputElement;
    await user.type(input, SECRET_VALUE);
    await user.click(screen.getByRole('button', { name: 'Save TAVILY_API_KEY' }));

    await waitFor(() =>
      expect(mocks.api.saveSecret).toHaveBeenCalledWith('TAVILY_API_KEY', SECRET_VALUE),
    );
    await waitFor(() => expect(input.value).toBe(''));
    expect(await screen.findByText('22 characters')).toBeVisible();
    expect(document.body.textContent).not.toContain(SECRET_VALUE);
    expect(screen.getByText('set')).toBeVisible();
    expect(document.cookie).toBe('');
    expect(setItem).not.toHaveBeenCalled();
    expect(card.textContent).not.toContain(SECRET_VALUE);
  });

  it('keeps the input value when the server rejects it, and clears it on success', async () => {
    mocks.api.saveSecret.mockRejectedValueOnce(
      new ApiError('bad_request', 'the value must not contain whitespace', 400),
    );
    const user = userEvent.setup();
    renderSetup();
    const input = (await screen.findByLabelText('Value for TAVILY_API_KEY')) as HTMLInputElement;
    await user.type(input, 'bad value');
    await user.click(screen.getByRole('button', { name: 'Save TAVILY_API_KEY' }));
    expect(await screen.findByText('the value must not contain whitespace')).toBeVisible();
    expect(input.value).toBe('bad value');
  });

  it('asks for confirmation before removing a secret', async () => {
    mocks.api.status.mockResolvedValue(setSecret(statusFixture(), 'TAVILY_API_KEY', 22));
    const user = userEvent.setup();
    renderSetup();
    await user.click(await screen.findByRole('button', { name: 'Remove TAVILY_API_KEY' }));
    expect(mocks.api.removeSecret).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog')).toHaveTextContent('Remove TAVILY_API_KEY?');
    await user.click(screen.getByRole('button', { name: 'Remove' }));
    await waitFor(() => expect(mocks.api.removeSecret).toHaveBeenCalledWith('TAVILY_API_KEY'));
    expect(await screen.findByText('TAVILY_API_KEY removed.')).toBeVisible();
  });

  it('shows the provider notice in a visible callout', async () => {
    const notice =
      'codex-cli uses your own ChatGPT login through the codex CLI. You are responsible for using it within OpenAI terms.';
    mocks.api.status.mockResolvedValue(
      statusFixture({
        provider: { ...statusFixture().provider, name: 'codex-cli', source: 'toml', notice },
      }),
    );
    renderSetup();
    expect(await screen.findByText(notice)).toBeVisible();
    expect(screen.getByText('Notice')).toBeVisible();
  });

  it('says the live check spends one Tavily credit before calling it', async () => {
    mocks.api.liveCheck.mockResolvedValue({
      services: [{ service: 'LLM API', ok: true, detail: 'key accepted' }],
    });
    const user = userEvent.setup();
    renderSetup();
    await user.click(await screen.findByRole('button', { name: 'Test connections' }));
    expect(mocks.api.liveCheck).not.toHaveBeenCalled();
    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveTextContent(/Tavily/i);
    expect(dialog).toHaveTextContent(/credit/i);
    await user.click(screen.getByRole('button', { name: 'Spend one credit and test' }));
    await waitFor(() => expect(mocks.api.liveCheck).toHaveBeenCalledTimes(1));
    expect(await screen.findByText('key accepted')).toBeVisible();
    expect(screen.getByText('accepted')).toBeVisible();
  });

  it('saves provider and settings through PUT /api/settings', async () => {
    const user = userEvent.setup();
    renderSetup();
    const provider = (await screen.findByLabelText('Which AI answers')) as HTMLSelectElement;
    await user.selectOptions(provider, 'claude-cli');
    await waitFor(() =>
      expect(mocks.api.saveSettings).toHaveBeenCalledWith({ provider: 'claude-cli' }),
    );
    expect(await screen.findByText('Provider saved.')).toBeVisible();

    const model = screen.getByLabelText('Model') as HTMLInputElement;
    await user.clear(model);
    await user.type(model, 'claude-sonnet');
    await user.click(screen.getByRole('button', { name: 'Save settings' }));
    await waitFor(() =>
      expect(mocks.api.saveSettings).toHaveBeenCalledWith({
        model: 'claude-sonnet',
        base_url: 'https://api.llmapi.ai',
        out_dir: '/home/u/.agents/skills',
      }),
    );
    expect(await screen.findByText('Settings saved.')).toBeVisible();
  });
});
