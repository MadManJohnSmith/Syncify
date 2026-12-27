export type NotificationKind = 'info' | 'success' | 'warning' | 'error' | 'progress';
export type NotificationCategory = 'download' | 'enrichment' | 'sync' | 'system' | 'backup';

export interface AppNotification {
    id: string;
    kind: NotificationKind;
    title: string;
    message: string;
    timestamp: string;
    category: NotificationCategory;
    metadata?: Record<string, unknown>;
}
