import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import { CreatePage } from './Create';
import { ApiError } from '../api/client';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { createResultFixture, saveResultFixture } from '../test/fixtures';
import type { InterviewResult, Proposal } from '../api/types';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

const interview: InterviewResult = {
  summary: 'A skill about Rust command line tools.',
  questions: [
    {
      id: 'q1',
      question: 'Which registry should the skill trust?',
      why: 'Sources must be named so claims can be verified.',
      suggestions: ['crates.io', 'docs.rs'],
    },
  ],
};

const proposal: Proposal = {
  name: 'rust-cli',
  purpose: 'Build Rust command line tools with clap',
  stack: 'Rust 1.82, clap 4',
  level: 'intermediate',
  language: 'Rust',
  triggers: ['create a rust cli'],
  notes: 'Prefer the derive API.',
};

function queue(...values: unknown[]) {
  for (const value of values) mocks.runJob.mockResolvedValueOnce(value);
}

async function reachInterview(user: ReturnType<typeof userEvent.setup>) {
  await user.type(
    await screen.findByLabelText('Describe the skill you want, in your own words'),
    'help me write rust command line tools',
  );
  await user.click(screen.getByRole('button', { name: 'Start the interview' }));
  await screen.findByText('Which registry should the skill trust?');
}

async function reachProposal(user: ReturnType<typeof userEvent.setup>) {
  await reachInterview(user);
  await user.click(screen.getByRole('button', { name: 'crates.io' }));
  await user.click(screen.getByRole('button', { name: 'Build the proposal' }));
  await screen.findByLabelText('Name (folder and frontmatter)');
}

async function reachPreview(user: ReturnType<typeof userEvent.setup>) {
  await reachProposal(user);
  await user.click(screen.getByRole('button', { name: 'Generate the skill' }));
  await screen.findByText('Preview');
}

function renderCreate() {
  return render(
    <I18nProvider initialLang="en">
      <CreatePage />
    </I18nProvider>,
  );
}

beforeEach(() => {
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
  mocks.api.saveSkill.mockResolvedValue(saveResultFixture);
});

describe('Create page', () => {
  it('walks all steps, keeps answers when going back and saves the skill', async () => {
    queue(interview, proposal, proposal, createResultFixture);
    const user = userEvent.setup();
    renderCreate();

    await reachInterview(user);
    expect(screen.getByText('Why this matters')).toBeVisible();
    expect(screen.getByText(/Sources must be named/)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'crates.io' }));
    const answer = screen.getByLabelText(
      'Your answer: Which registry should the skill trust?',
    ) as HTMLTextAreaElement;
    expect(answer.value).toBe('crates.io');

    await user.click(screen.getByRole('button', { name: 'Build the proposal' }));
    const name = (await screen.findByLabelText('Name (folder and frontmatter)')) as HTMLInputElement;
    expect(name.value).toBe('rust-cli');
    expect(screen.getByDisplayValue('Prefer the derive API.')).toBeVisible();

    await user.click(screen.getByRole('button', { name: 'Back to the interview' }));
    expect(
      (screen.getByLabelText('Your answer: Which registry should the skill trust?') as HTMLTextAreaElement)
        .value,
    ).toBe('crates.io');
    await user.click(screen.getByRole('button', { name: 'Build the proposal' }));
    await screen.findByLabelText('Name (folder and frontmatter)');

    await user.click(screen.getByRole('button', { name: 'Generate the skill' }));
    expect(await screen.findByText('Preview')).toBeVisible();
    expect(screen.getByText(/Use clap 4\./)).toBeVisible();
    expect(mocks.api.startCreate).not.toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: 'Save skill' }));
    await waitFor(() => expect(mocks.api.saveSkill).toHaveBeenCalledTimes(1));
    expect(mocks.api.saveSkill).toHaveBeenCalledWith({
      name: 'rust-cli',
      raw: createResultFixture.raw,
      overwrite: false,
      confirm_errors: false,
    });
    expect(await screen.findByText(saveResultFixture.path)).toBeVisible();
    expect(screen.getByText(/Run \/reload in your Pi session/)).toBeVisible();
    expect(screen.queryByText(/localStorage/i)).toBeNull();
  });

  it('fills the answer from a suggestion chip and allows skipping', async () => {
    queue(interview, proposal);
    const user = userEvent.setup();
    renderCreate();
    await reachInterview(user);
    await user.click(screen.getByRole('button', { name: 'docs.rs' }));
    expect(
      (screen.getByLabelText('Your answer: Which registry should the skill trust?') as HTMLTextAreaElement)
        .value,
    ).toBe('docs.rs');
    await user.click(screen.getByRole('button', { name: 'Skip' }));
    expect(screen.getByText('Skipped')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Build the proposal' }));
    await waitFor(() => expect(mocks.runJob).toHaveBeenCalledTimes(2));
  });

  it('validates the name as kebab-case while typing and disables Generate', async () => {
    queue(interview, proposal);
    const user = userEvent.setup();
    renderCreate();
    await reachProposal(user);
    const name = screen.getByLabelText('Name (folder and frontmatter)') as HTMLInputElement;
    await user.clear(name);
    await user.type(name, 'Bad Name');
    expect(screen.getByText(/lowercase letters, digits and single hyphens/)).toBeVisible();
    expect(screen.getByRole('button', { name: 'Generate the skill' })).toBeDisabled();
    await user.clear(name);
    await user.type(name, 'good-name');
    expect(screen.queryByText(/lowercase letters, digits and single hyphens/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Generate the skill' })).toBeEnabled();
  });

  it('asks for explicit overwrite confirmation on 409 and retries', async () => {
    queue(interview, proposal, createResultFixture);
    mocks.api.saveSkill
      .mockRejectedValueOnce(new ApiError('conflict', 'skill already exists', 409))
      .mockResolvedValueOnce(saveResultFixture);
    const user = userEvent.setup();
    renderCreate();
    await reachPreview(user);
    await user.click(screen.getByRole('button', { name: 'Save skill' }));
    expect(await screen.findByText('This skill already exists')).toBeVisible();
    expect(mocks.api.saveSkill).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole('button', { name: 'Overwrite' }));
    await waitFor(() => expect(mocks.api.saveSkill).toHaveBeenCalledTimes(2));
    expect(mocks.api.saveSkill.mock.calls[1]?.[0]).toMatchObject({ overwrite: true });
    expect(await screen.findByText(saveResultFixture.path)).toBeVisible();
  });

  it('shows the lint findings on 422 and needs an explicit save anyway', async () => {
    queue(interview, proposal, createResultFixture);
    mocks.api.saveSkill
      .mockRejectedValueOnce(
        new ApiError('lint_errors', 'the skill has lint errors', 422, {
          errors: 1,
          warnings: 0,
          tokens: 400,
          findings: [{ severity: 'error', code: 'name-mismatch', message: 'name must equal the folder' }],
        }),
      )
      .mockResolvedValueOnce(saveResultFixture);
    const user = userEvent.setup();
    renderCreate();
    await reachPreview(user);
    await user.click(screen.getByRole('button', { name: 'Save skill' }));
    expect(await screen.findByText('Lint found errors')).toBeVisible();
    expect(screen.getByText('name must equal the folder')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Save anyway' }));
    await waitFor(() => expect(mocks.api.saveSkill).toHaveBeenCalledTimes(2));
    expect(mocks.api.saveSkill.mock.calls[1]?.[0]).toMatchObject({ confirm_errors: true });
    expect(await screen.findByText(saveResultFixture.path)).toBeVisible();
  });

  it('sends only one save when Overwrite is clicked twice', async () => {
    queue(interview, proposal, createResultFixture);
    let release: (value: typeof saveResultFixture) => void = () => {};
    mocks.api.saveSkill
      .mockRejectedValueOnce(new ApiError('conflict', 'skill already exists', 409))
      .mockImplementationOnce(() => new Promise<typeof saveResultFixture>((resolve) => {
        release = resolve;
      }));
    const user = userEvent.setup();
    renderCreate();
    await reachPreview(user);
    await user.click(screen.getByRole('button', { name: 'Save skill' }));
    const overwrite = await screen.findByRole('button', { name: 'Overwrite' });
    await user.dblClick(overwrite);
    // One request for the conflict, one for the accepted overwrite: never two.
    expect(mocks.api.saveSkill).toHaveBeenCalledTimes(2);
    release(saveResultFixture);
    expect(await screen.findByText(saveResultFixture.path)).toBeVisible();
  });

  it('disables Save skill while the request is in flight', async () => {
    queue(interview, proposal, createResultFixture);
    let release: (value: typeof saveResultFixture) => void = () => {};
    mocks.api.saveSkill.mockImplementationOnce(() => new Promise<typeof saveResultFixture>((resolve) => {
      release = resolve;
    }));
    const user = userEvent.setup();
    renderCreate();
    await reachPreview(user);
    await user.click(screen.getByRole('button', { name: 'Save skill' }));
    expect(screen.getByRole('button', { name: 'Save skill' })).toBeDisabled();
    release(saveResultFixture);
    expect(await screen.findByText(saveResultFixture.path)).toBeVisible();
  });

  it('disables the running step and cancels the job on request', async () => {
    mocks.runJob.mockImplementation(
      (_start: unknown, _onProgress: unknown, options: { signal?: AbortSignal }) =>
        new Promise((_resolve, reject) => {
          options.signal?.addEventListener('abort', () =>
            reject(new ApiError('cancelled', 'the job was cancelled')),
          );
        }),
    );
    const user = userEvent.setup();
    renderCreate();
    await user.type(
      await screen.findByLabelText('Describe the skill you want, in your own words'),
      'help me write rust command line tools',
    );
    await user.click(screen.getByRole('button', { name: 'Start the interview' }));
    const cancel = await screen.findByRole('button', { name: 'Cancel job' });
    expect(screen.getByRole('button', { name: 'Start the interview' })).toBeDisabled();
    await user.click(cancel);
    expect(await screen.findByText('Job cancelled.')).toBeVisible();
  });
});
