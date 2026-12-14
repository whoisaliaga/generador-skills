import { beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import { SkillsPage } from './Skills';
import { resetApiMocks, type ApiMocks } from '../test/apiMock';
import { skillsFixture, staleFixture } from '../test/fixtures';

const mocks = vi.hoisted(() => ({ api: {} as ApiMocks, runJob: vi.fn() }));

vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>();
  return { ...actual, api: mocks.api, runJob: mocks.runJob };
});

function renderSkills() {
  return render(
    <I18nProvider initialLang="en">
      <SkillsPage />
    </I18nProvider>,
  );
}

beforeEach(() => {
  resetApiMocks(mocks.api);
  mocks.runJob.mockReset();
  mocks.api.skills.mockResolvedValue(skillsFixture);
  mocks.api.stale.mockResolvedValue(staleFixture);
});

describe('Skills page', () => {
  it('shows the stale summary and a badge per state with the outdated items', async () => {
    renderSkills();
    expect(await screen.findByText(staleFixture.summary.text)).toBeVisible();

    expect(screen.getByText('may be outdated')).toBeVisible();
    expect(screen.getByText('current')).toBeVisible();
    expect(screen.getByText('not checked')).toBeVisible();
    expect(screen.getByText('check failed')).toBeVisible();

    expect(screen.getAllByText('0 errors').length).toBeGreaterThan(0);
    expect(screen.getByText('1 warnings')).toBeVisible();
    expect(screen.getByText('640 tokens')).toBeVisible();
    expect(screen.getByText('clap stated 3 → latest 4')).toBeVisible();
    const source = screen.getByRole('link', { name: 'source' });
    expect(source).toHaveAttribute('href', 'https://crates.io/crates/clap');
    expect(source).toHaveAttribute('target', '_blank');
    expect(source).toHaveAttribute('rel', 'noopener noreferrer');
  });

  it('links each skill to its detail, update and suggest pages', async () => {
    renderSkills();
    const open = await screen.findByRole('link', { name: 'Open rust-cli' });
    expect(open).toHaveAttribute('href', '#/skills/rust-cli');
    expect(screen.getByRole('link', { name: 'Update rust-cli' })).toHaveAttribute(
      'href',
      '#/update/rust-cli',
    );
    expect(screen.getByRole('link', { name: 'Suggest topics for rust-cli' })).toHaveAttribute(
      'href',
      '#/suggest/rust-cli',
    );
  });

  it('runs the stale refresh as a job and refreshes the list', async () => {
    mocks.runJob.mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderSkills();
    await screen.findByText(staleFixture.summary.text);
    await user.click(screen.getByRole('button', { name: 'Check for updates' }));
    await waitFor(() => expect(mocks.runJob).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(mocks.api.skills).toHaveBeenCalledTimes(2));
    expect(mocks.api.stale).toHaveBeenCalledTimes(2);
  });

  it('keeps the server summary when at least one skill was checked', async () => {
    renderSkills();
    expect(await screen.findByText(staleFixture.summary.text)).toBeVisible();
    expect(
      screen.queryByText('No skills have been checked yet. Press Check for updates.'),
    ).toBeNull();
  });

  it('replaces the server summary with a neutral message when every skill is unknown', async () => {
    const unknown = skillsFixture.map((skill) => ({
      ...skill,
      stale: { ...skill.stale, state: 'unknown' as const, checked_at: null, outdated: [] },
    }));
    const serverText = '0 skills may be outdated.';
    mocks.api.skills.mockResolvedValueOnce(unknown);
    mocks.api.stale.mockResolvedValueOnce({
      statuses: unknown.map((skill) => skill.stale),
      summary: { text: serverText, outdated_skills: 0, checked_skills: 0 },
    });
    renderSkills();
    expect(
      await screen.findByText('No skills have been checked yet. Press Check for updates.'),
    ).toBeVisible();
    expect(screen.queryByText(serverText)).toBeNull();
  });

  it('localises the neutral summary in Spanish', async () => {
    const unknown = skillsFixture.map((skill) => ({
      ...skill,
      stale: { ...skill.stale, state: 'unknown' as const, checked_at: null, outdated: [] },
    }));
    mocks.api.skills.mockResolvedValueOnce(unknown);
    mocks.api.stale.mockResolvedValueOnce({
      statuses: unknown.map((skill) => skill.stale),
      summary: { text: '0 skills may be outdated.', outdated_skills: 0, checked_skills: 0 },
    });
    render(
      <I18nProvider initialLang="es">
        <SkillsPage />
      </I18nProvider>,
    );
    expect(
      await screen.findByText('Todavía no se ha comprobado ninguna skill. Pulsa Buscar actualizaciones.'),
    ).toBeVisible();
  });

  it('shows an empty state when no skill is installed', async () => {
    mocks.api.skills.mockResolvedValueOnce([]);
    mocks.api.stale.mockResolvedValueOnce({ statuses: [], summary: { text: '', outdated_skills: 0, checked_skills: 0 } });
    renderSkills();
    expect(await screen.findByText('No skills installed yet.')).toBeVisible();
  });
});
