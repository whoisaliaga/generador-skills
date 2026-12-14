import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import { UpdatePage } from './Update';
import { ApiError } from '../api/client';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { analysisFixture, saveResultFixture } from '../test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

function renderUpdate() {
  return render(
    <I18nProvider initialLang="en">
      <UpdatePage name="rust-cli" />
    </I18nProvider>,
  );
}

async function analyze(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole('button', { name: 'Analyze against the market' }));
  await screen.findByText('Claims');
}

beforeEach(() => {
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
  mocks.runJob.mockResolvedValue(analysisFixture);
  mocks.api.applyUpdate.mockResolvedValue({
    path: saveResultFixture.path,
    applied: 1,
    reload_hint: saveResultFixture.reload_hint,
  });
});

describe('Update page', () => {
  it('lists claims and only sends the checked changed ids', async () => {
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);

    expect(screen.getByText('clap')).toBeVisible();
    expect(screen.getByText('4')).toBeVisible();
    expect(
      screen.getByText('No source could confirm this claim, so it is left untouched.'),
    ).toBeVisible();

    const rows = screen.getAllByRole('row');
    const clapRow = rows.find((row) => within(row).queryByText('clap'));
    const rustRow = rows.find((row) => within(row).queryByText('rust'));
    expect(clapRow).toBeDefined();
    expect(within(clapRow!).getByRole('checkbox')).toBeChecked();
    expect(within(rustRow!).queryByRole('checkbox')).toBeNull();

    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    await waitFor(() =>
      expect(mocks.api.applyUpdate).toHaveBeenCalledWith({
        analysis_id: 'a1',
        accepted: ['i1'],
      }),
    );
    expect(await screen.findByText('Written to /home/u/.agents/skills/rust-cli/SKILL.md')).toBeVisible();
  });

  it('disables Apply when nothing is selected', async () => {
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    const apply = screen.getByRole('button', { name: 'Apply selected changes' });
    expect(apply).toBeEnabled();
    await user.click(screen.getByLabelText('Select all changed claims'));
    expect(apply).toBeDisabled();
    expect(mocks.api.applyUpdate).not.toHaveBeenCalled();
  });

  it('unchecking one changed claim removes it from accepted', async () => {
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    const rows = screen.getAllByRole('row');
    const clapRow = rows.find((row) => within(row).queryByText('clap'));
    await user.click(within(clapRow!).getByRole('checkbox'));
    expect(screen.getByRole('button', { name: 'Apply selected changes' })).toBeDisabled();

    // Re-check and apply so the accepted list is observed again.
    await user.click(within(clapRow!).getByRole('checkbox'));
    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    await waitFor(() =>
      expect(mocks.api.applyUpdate).toHaveBeenCalledWith({ analysis_id: 'a1', accepted: ['i1'] }),
    );
  });

  it('offers a re-analyze when the skill changed since the analysis', async () => {
    mocks.api.applyUpdate.mockRejectedValueOnce(
      new ApiError('conflict', 'the skill changed since the analysis', 409),
    );
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    expect(await screen.findByText('The skill changed since the analysis')).toBeVisible();
    expect(mocks.api.applyUpdate).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole('button', { name: 'Analyze again' }));
    await waitFor(() => expect(mocks.runJob).toHaveBeenCalledTimes(2));
  });

  it('shows the reload hint after applying', async () => {
    mocks.api.applyUpdate.mockResolvedValue({ ...saveResultFixture, applied: 1 });
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    expect(await screen.findByText('1 change(s) applied.')).toBeVisible();
    expect(screen.getByText(/Run \/reload in your Pi session/)).toBeVisible();
  });

  it('marks Apply as done and never sends a second apply', async () => {
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    expect(await screen.findByText('1 change(s) applied.')).toBeVisible();

    const done = screen.getByRole('button', { name: 'Applied' });
    expect(done).toBeDisabled();
    expect(done).toHaveAttribute('aria-disabled', 'true');
    await user.click(done);
    expect(mocks.api.applyUpdate).toHaveBeenCalledTimes(1);
  });

  it('clears the finished analysis when Analyze again is pressed', async () => {
    const user = userEvent.setup();
    renderUpdate();
    await analyze(user);
    await user.click(screen.getByRole('button', { name: 'Apply selected changes' }));
    await screen.findByText('1 change(s) applied.');

    // The second analysis never settles, so the old review must already be gone.
    mocks.runJob.mockImplementation(() => new Promise(() => {}));
    await user.click(screen.getByRole('button', { name: 'Analyze again' }));
    await waitFor(() => expect(screen.queryByText('Claims')).toBeNull());
    expect(screen.queryByText('clap')).toBeNull();
    expect(screen.queryByText('1 change(s) applied.')).toBeNull();
  });
});
