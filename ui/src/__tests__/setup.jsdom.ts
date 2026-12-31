/**
 * Vitest jsdom-only setup file
 * Enables automatic Vue component unmounting between DOM tests
 */
import { afterEach } from 'vitest';
import { enableAutoUnmount } from '@vue/test-utils';

enableAutoUnmount(afterEach);
