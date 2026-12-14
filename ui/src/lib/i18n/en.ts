/**
 * Inglese (predisposto, D5): le chiavi mancanti ricadono sull'italiano. Tradotte per ora
 * solo le stringhe più visibili; il resto si completa quando la lingua sarà selezionabile.
 */
import type { MessageKey } from './it';

export const en: Partial<Record<MessageKey, string>> = {
  'common.back': 'Back',
  'common.cancel': 'Cancel',
  'common.close': 'Close',
  'common.confirm': 'Confirm',
  'common.next': 'Next',
  'common.retry': 'Retry',
  'count.services_one': '{count} service',
  'count.services_other': '{count} services',
  'count.projects_one': '{count} project',
  'count.projects_other': '{count} projects',
  'kind.group': 'Group',
  'kind.project': 'Project',
  'kind.service': 'Service',
  'health.idle': 'All good',
  'health.running': 'Running',
  'health.warning': 'Warning',
  'health.error': 'Error',
  'health.analyzing': 'AI analysis',
  'health.unknown': 'Not checked',
  'palette.open': 'Search or run a command…',
  'settings.title': 'Settings',
  'workspace.rescan': 'Rescan',
  'dock.title': 'Operations',
  'dock.idle': 'No operations running',
  'action.dockerBuild': 'Docker build',
  'action.dockerPush': 'Docker push',
  'action.dockerBuildPush': 'Docker build & push',
  'action.dockerConfig': 'Configure Docker…',
  'dockerDialog.title': 'Docker build & push',
  'dockerConfig.title': 'Docker settings',
  'dockerConfig.save': 'Save',
};
