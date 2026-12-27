// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import * as tauri from './tauri';
import { daemonMeetsFloor } from "./tauri";

const mockInvoke = vi.mocked(invoke);

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue(undefined as any);
});

describe('remote access consent bridge', () => {
  it('reconnects only transport with the expected revision and no enable flag', async () => {
    mockInvoke.mockResolvedValue({ status: 'starting' });
    await expect(tauri.reconnectRemoteAccess('revision-1')).resolves.toEqual({ status: 'starting' });
    expect(mockInvoke.mock.calls).toEqual([['reconnect_remote_access', { expectedRevision: 'revision-1' }]]);
  });
  it('loads only the native frontend-safe profile view', async () => {
    mockInvoke.mockResolvedValue(null);
    await expect(tauri.getRemoteAccessProfile()).resolves.toBeNull();
    expect(mockInvoke).toHaveBeenCalledWith('get_remote_access_profile');
  });

  it('passes an explicit Space and expected revision without enabling access', async () => {
    await tauri.configureRemoteAccess({ kind: 'space', name: 'review' }, 'revision-1');
    expect(mockInvoke).toHaveBeenCalledWith('configure_remote_access', {
      scope: { kind: 'space', name: 'review' }, expectedRevision: 'revision-1',
    });
  });

  it('passes the whole library as its own choice, never as a Space name', async () => {
    await tauri.configureRemoteAccess({ kind: 'wholeLibrary' }, 'revision-1');
    expect(mockInvoke).toHaveBeenCalledWith('configure_remote_access', {
      scope: { kind: 'wholeLibrary' }, expectedRevision: 'revision-1',
    });
  });

  it('requires the current consent revision for enable and omits credentials', async () => {
    await tauri.toggleRemoteAccess(true, 'revision-2');
    expect(mockInvoke).toHaveBeenCalledWith('toggle_remote_access', {
      enabled: true, expectedRevision: 'revision-2',
    });
    await tauri.toggleRemoteAccess(false);
    expect(mockInvoke).toHaveBeenLastCalledWith('toggle_remote_access', {
      enabled: false, expectedRevision: null,
    });
  });

  it('passes null revision when configuring a first profile', async () => {
    await tauri.configureRemoteAccess({ kind: 'space', name: 'review' });
    expect(mockInvoke).toHaveBeenCalledWith('configure_remote_access', {
      scope: { kind: 'space', name: 'review' }, expectedRevision: null,
    });
  });

  it('inspects pairing with the current revision and exact pairing ID', async () => {
    await tauri.inspectRemotePairing('revision-3', 'pairing-1');
    expect(mockInvoke).toHaveBeenCalledWith('inspect_remote_pairing', {
      expectedRevision: 'revision-3', pairingId: 'pairing-1',
    });
  });

  it('approves the inspected pairing without dropping consent fields', async () => {
    const inspected: tauri.RemotePairing = {
      pairingId: 'pairing-1', clientId: 'client-1',
      resource: 'https://relay.wenlan.app/mcp', scopes: ['wenlan:query'],
      expiresAt: 1900000000,
    };
    await tauri.approveRemotePairing('revision-3', inspected);
    // Search only unless the person chose otherwise.
    expect(mockInvoke).toHaveBeenCalledWith('approve_remote_pairing', {
      expectedRevision: 'revision-3', inspected, access: 'query',
    });
    await tauri.approveRemotePairing('revision-3', inspected, 'write');
    expect(mockInvoke).toHaveBeenLastCalledWith('approve_remote_pairing', {
      expectedRevision: 'revision-3', inspected, access: 'write',
    });
  });

  it('preserves the revision and optional cursor when listing grants', async () => {
    await tauri.listRemoteGrants('revision-3');
    expect(mockInvoke).toHaveBeenLastCalledWith('list_remote_grants', {
      expectedRevision: 'revision-3', cursor: null,
    });
    await tauri.listRemoteGrants('revision-3', 'next-page');
    expect(mockInvoke).toHaveBeenLastCalledWith('list_remote_grants', {
      expectedRevision: 'revision-3', cursor: 'next-page',
    });
  });

  it('revokes the exact grant under the current revision', async () => {
    await tauri.revokeRemoteGrant('revision-3', 'grant-1');
    expect(mockInvoke).toHaveBeenCalledWith('revoke_remote_grant', {
      expectedRevision: 'revision-3', grantId: 'grant-1',
    });
  });

  it('takes a waiting pairing link without forwarding arguments', async () => {
    mockInvoke.mockResolvedValueOnce('a'.repeat(64));
    await expect(tauri.takeRemotePairingLink()).resolves.toBe('a'.repeat(64));
    expect(mockInvoke).toHaveBeenCalledWith('take_remote_pairing_link');
  });

  it('looks a request up by the short code under the current revision', async () => {
    await tauri.lookupRemotePairing('revision-3', 'K7MQ-4WXZ');
    expect(mockInvoke).toHaveBeenCalledWith('lookup_remote_pairing', {
      expectedRevision: 'revision-3', code: 'K7MQ-4WXZ',
    });
  });

  it('declines the exact request under the current revision', async () => {
    await tauri.denyRemotePairing('revision-3', 'pairing-1');
    expect(mockInvoke).toHaveBeenCalledWith('deny_remote_pairing', {
      expectedRevision: 'revision-3', pairingId: 'pairing-1',
    });
  });

  it('renews under the current revision and nothing else', async () => {
    mockInvoke.mockResolvedValueOnce({ status: 'starting' });
    await expect(tauri.renewRemoteAccess('revision-3')).resolves.toEqual({ status: 'starting' });
    expect(mockInvoke).toHaveBeenCalledWith('renew_remote_access', { expectedRevision: 'revision-3' });
  });

  it('takes the waiting notice without forwarding arguments, once', async () => {
    mockInvoke.mockResolvedValueOnce({ kind: 'expired' });
    await expect(tauri.takeRemoteAccessNotice()).resolves.toEqual({ kind: 'expired' });
    expect(mockInvoke).toHaveBeenCalledWith('take_remote_access_notice');
    mockInvoke.mockResolvedValueOnce(null);
    await expect(tauri.takeRemoteAccessNotice()).resolves.toBeNull();
  });

  it('queries status and connection health without forwarding arguments', async () => {
    await tauri.getRemoteAccessStatus();
    expect(mockInvoke).toHaveBeenLastCalledWith('get_remote_access_status');
    await tauri.testRemoteMcpConnection();
    expect(mockInvoke).toHaveBeenLastCalledWith('test_remote_mcp_connection');
  });
});

describe('search', () => {
  it('calls invoke with explicit args', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.search('test query', 5, 'local_files');
    expect(mockInvoke).toHaveBeenCalledWith('search', {
      query: 'test query',
      limit: 5,
      sourceFilter: 'local_files',
    });
  });

  it('defaults limit to 10 and sourceFilter to null when not provided', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.search('hello');
    expect(mockInvoke).toHaveBeenCalledWith('search', {
      query: 'hello',
      limit: 10,
      sourceFilter: null,
    });
  });
});

describe('getIndexStatus', () => {
  it('calls invoke with no args', async () => {
    await tauri.getIndexStatus();
    expect(mockInvoke).toHaveBeenCalledWith('get_index_status');
  });
});

describe('getActivity', () => {
  const withoutRefinement = {
    state: 'up_to_date',
    last_activity_at: null,
    assets: [],
    everyday: { job: 'everyday', lane: 'none', model: null, mode: 'unconfigured', available: false },
    synthesis: { job: 'synthesis', lane: 'none', model: null, mode: 'unconfigured', available: false },
  };

  it('fills zero suggestions when an older daemon sends no refinement', async () => {
    mockInvoke.mockResolvedValue(withoutRefinement);

    const activity = await tauri.getActivity();

    expect(mockInvoke).toHaveBeenCalledWith('get_activity');
    expect(activity.refinement).toEqual({ ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] });
  });

  it('keeps the refinement the daemon sent', async () => {
    const refinement = {
      ready_for_review: 2,
      not_ready: 1,
      groups: [{ action: 'entity_merge', status: 'pending', count: 1 }],
    };
    mockInvoke.mockResolvedValue({ ...withoutRefinement, refinement });

    await expect(tauri.getActivity()).resolves.toMatchObject({ refinement });
  });
});

describe('guarded quit bridge', () => {
  it('acknowledges the exact native quit delivery', async () => {
    mockInvoke.mockResolvedValue(true);

    await expect(tauri.acknowledgeGuardedQuitRequest(7, 3)).resolves.toBe(true);
    expect(mockInvoke).toHaveBeenCalledWith('acknowledge_guarded_quit_request', {
      requestId: 7,
      deliveryId: 3,
    });
  });

  it('cancels only the current native quit request', async () => {
    mockInvoke.mockResolvedValue(true);

    await expect(tauri.cancelGuardedQuitRequest(7, 2)).resolves.toBe(true);
    expect(mockInvoke).toHaveBeenCalledWith('cancel_guarded_quit_request', {
      requestId: 7,
      deliveryId: 2,
    });
  });
});

describe('addWatchPath', () => {
  it('calls invoke with path arg', async () => {
    await tauri.addWatchPath('/home/user/docs');
    expect(mockInvoke).toHaveBeenCalledWith('add_watch_path', { path: '/home/user/docs' });
  });
});

describe('removeWatchPath', () => {
  it('calls invoke with path arg', async () => {
    await tauri.removeWatchPath('/home/user/docs');
    expect(mockInvoke).toHaveBeenCalledWith('remove_watch_path', { path: '/home/user/docs' });
  });
});

describe('listWatchPaths', () => {
  it('calls invoke with no args', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listWatchPaths();
    expect(mockInvoke).toHaveBeenCalledWith('list_watch_paths');
  });
});

describe('registered sources', () => {
  it('listRegisteredSources calls invoke with no args', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listRegisteredSources();
    expect(mockInvoke).toHaveBeenCalledWith('list_registered_sources');
  });

  it('addSource preserves sourceType arg casing', async () => {
    const source = {
      id: 'obsidian-vault',
      source_type: 'obsidian',
      path: '/Users/test/vault',
      status: 'Active',
      last_sync: null,
      file_count: 0,
      memory_count: 0,
    };
    mockInvoke.mockResolvedValue(source);

    await expect(tauri.addSource('obsidian', '/Users/test/vault')).resolves.toEqual(source);

    expect(mockInvoke).toHaveBeenCalledWith('add_source', {
      sourceType: 'obsidian',
      path: '/Users/test/vault',
    });
  });

  it('removeSource passes id', async () => {
    await tauri.removeSource('obsidian-vault');
    expect(mockInvoke).toHaveBeenCalledWith('remove_source', { id: 'obsidian-vault' });
  });

  it('syncRegisteredSource passes id', async () => {
    const stats = { files_found: 4, ingested: 2, skipped: 1, errors: 0 };
    mockInvoke.mockResolvedValue(stats);

    await expect(tauri.syncRegisteredSource('obsidian-vault')).resolves.toEqual(stats);

    expect(mockInvoke).toHaveBeenCalledWith('sync_registered_source', {
      id: 'obsidian-vault',
    });
  });
});

describe('deleteFileChunks', () => {
  it('calls invoke with source and sourceId', async () => {
    await tauri.deleteFileChunks('local_files', 'abc123');
    expect(mockInvoke).toHaveBeenCalledWith('delete_file_chunks', {
      source: 'local_files',
      sourceId: 'abc123',
    });
  });
});

describe('deleteByTimeRange', () => {
  it('calls invoke with start and end timestamps', async () => {
    await tauri.deleteByTimeRange(1000000, 2000000);
    expect(mockInvoke).toHaveBeenCalledWith('delete_by_time_range', {
      start: 1000000,
      end: 2000000,
    });
  });
});

describe('quickCapture', () => {
  it('calls invoke with req object', async () => {
    mockInvoke.mockResolvedValue(42);
    const req = { title: 'My note', content: 'Some content', tags: ['tag1'] };
    const result = await tauri.quickCapture(req);
    expect(mockInvoke).toHaveBeenCalledWith('quick_capture', { req });
    expect(result).toBe(42);
  });

  it('works with minimal req (content only)', async () => {
    mockInvoke.mockResolvedValue(1);
    await tauri.quickCapture({ content: 'Just content' });
    expect(mockInvoke).toHaveBeenCalledWith('quick_capture', {
      req: { content: 'Just content' },
    });
  });
});

describe('listAllTags', () => {
  it('calls invoke with no args', async () => {
    await tauri.listAllTags();
    expect(mockInvoke).toHaveBeenCalledWith('list_all_tags');
  });
});

describe('setDocumentTags', () => {
  it('calls invoke with source, sourceId, and tags', async () => {
    mockInvoke.mockResolvedValue(['tag1', 'tag2']);
    await tauri.setDocumentTags('local_files', 'doc1', ['tag1', 'tag2']);
    expect(mockInvoke).toHaveBeenCalledWith('set_document_tags', {
      source: 'local_files',
      sourceId: 'doc1',
      tags: ['tag1', 'tag2'],
    });
  });
});

describe('patchDocumentTag', () => {
  it('calls invoke with one atomic tag action', async () => {
    mockInvoke.mockResolvedValue(['human', 'reviewed']);
    await tauri.patchDocumentTag('zotero', 'zotero::doc1', 'reviewed', 'add');
    expect(mockInvoke).toHaveBeenCalledWith('patch_document_tag', {
      source: 'zotero', sourceId: 'zotero::doc1', tag: 'reviewed', action: 'add',
    });
  });
});

describe('createEntity', () => {
  it('calls invoke with name, entityType, and explicit domain', async () => {
    mockInvoke.mockResolvedValue('entity-id-1');
    await tauri.createEntity('Alice', 'person', 'work');
    expect(mockInvoke).toHaveBeenCalledWith('create_entity_cmd', {
      name: 'Alice',
      entityType: 'person',
      domain: 'work',
    });
  });

  it('defaults domain to null when not provided', async () => {
    mockInvoke.mockResolvedValue('entity-id-2');
    await tauri.createEntity('Bob', 'person');
    expect(mockInvoke).toHaveBeenCalledWith('create_entity_cmd', {
      name: 'Bob',
      entityType: 'person',
      domain: null,
    });
  });
});

describe('addObservation', () => {
  it('calls invoke with all explicit args', async () => {
    mockInvoke.mockResolvedValue('obs-id-1');
    await tauri.addObservation('entity-1', 'Likes coffee', 'claude', 0.9);
    expect(mockInvoke).toHaveBeenCalledWith('add_observation_cmd', {
      entityId: 'entity-1',
      content: 'Likes coffee',
      sourceAgent: 'claude',
      confidence: 0.9,
    });
  });

  it('defaults sourceAgent and confidence to null when not provided', async () => {
    mockInvoke.mockResolvedValue('obs-id-2');
    await tauri.addObservation('entity-1', 'Likes tea');
    expect(mockInvoke).toHaveBeenCalledWith('add_observation_cmd', {
      entityId: 'entity-1',
      content: 'Likes tea',
      sourceAgent: null,
      confidence: null,
    });
  });
});

describe('listMemoriesRich', () => {
  it('calls invoke with all explicit args', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listMemoriesRich('work', 'fact', true, 50);
    expect(mockInvoke).toHaveBeenCalledWith('list_memories_cmd', {
      domain: 'work',
      memoryType: 'fact',
      confirmed: true,
      limit: 50,
      held: null,
    });
  });

  it('defaults all optional args to null when not provided', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listMemoriesRich();
    expect(mockInvoke).toHaveBeenCalledWith('list_memories_cmd', {
      domain: null,
      memoryType: null,
      confirmed: null,
      limit: null,
      held: null,
    });
  });
});

describe('updateMemory', () => {
  it('calls invoke with all explicit args', async () => {
    await tauri.updateMemory('src-id-1', 'New content', 'personal', true, 'fact');
    expect(mockInvoke).toHaveBeenCalledWith('update_memory_cmd', {
      sourceId: 'src-id-1',
      content: 'New content',
      domain: 'personal',
      confirmed: true,
      memoryType: 'fact',
    });
  });

  it('defaults optional args to null when not provided', async () => {
    await tauri.updateMemory('src-id-2');
    expect(mockInvoke).toHaveBeenCalledWith('update_memory_cmd', {
      sourceId: 'src-id-2',
      content: null,
      domain: null,
      confirmed: null,
      memoryType: null,
    });
  });
});

describe('getProfile', () => {
  it('calls invoke with no args', async () => {
    mockInvoke.mockResolvedValue(null);
    await tauri.getProfile();
    expect(mockInvoke).toHaveBeenCalledWith('get_profile');
  });
});

describe('listAgents', () => {
  it('calls invoke with no args', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listAgents();
    expect(mockInvoke).toHaveBeenCalledWith('list_agents');
  });
});

describe('deleteAgent', () => {
  it('calls invoke with name arg', async () => {
    await tauri.deleteAgent('my-agent');
    expect(mockInvoke).toHaveBeenCalledWith('delete_agent', { name: 'my-agent' });
  });
});

describe('pinMemory', () => {
  it('calls invoke with sourceId', async () => {
    await tauri.pinMemory('src-id-pin');
    expect(mockInvoke).toHaveBeenCalledWith('pin_memory', { sourceId: 'src-id-pin' });
  });
});

describe('unpinMemory', () => {
  it('calls invoke with sourceId', async () => {
    await tauri.unpinMemory('src-id-unpin');
    expect(mockInvoke).toHaveBeenCalledWith('unpin_memory', { sourceId: 'src-id-unpin' });
  });
});

describe('enrichment status', () => {
  it('getEnrichmentStatus passes sourceId', async () => {
    mockInvoke.mockResolvedValue({
      source_id: 'mem-1',
      summary: 'complete',
      steps: [{ step: 'classify', status: 'done', error: null, attempts: 1 }],
    });

    const result = await tauri.getEnrichmentStatus('mem-1');

    expect(mockInvoke).toHaveBeenCalledWith('get_enrichment_status', {
      sourceId: 'mem-1',
    });
    expect(result.summary).toBe('complete');
  });
});

describe('refinery queue', () => {
  it('lists daemon refinery proposals with a limit', async () => {
    const response = {
      proposals: [
        {
          id: 'ref-1',
          action: 'entity_merge',
          source_ids: ['mem-a', 'mem-b'],
          payload: {
            action: 'entity_merge',
            existing_id: 'ent-a',
            new_id: 'ent-b',
            similarity: 0.86,
          },
          confidence: 0.86,
          created_at: '2026-06-26T00:00:00Z',
        },
      ],
    };
    mockInvoke.mockResolvedValue(response);

    await expect(tauri.listRefinements(6)).resolves.toEqual(response);

    expect(mockInvoke).toHaveBeenCalledWith('list_refinements', { limit: 6, includeFound: false });
  });

  it('accepts and rejects daemon refinery proposals by id', async () => {
    mockInvoke
      .mockResolvedValueOnce({ id: 'ref-1', action_applied: 'entity_merge' })
      .mockResolvedValueOnce({ id: 'ref-1' });

    await expect(tauri.acceptRefinement('ref-1')).resolves.toEqual({
      id: 'ref-1',
      action_applied: 'entity_merge',
    });
    await expect(tauri.rejectRefinement('ref-1')).resolves.toEqual({ id: 'ref-1' });

    expect(mockInvoke).toHaveBeenNthCalledWith(1, 'accept_refinement', { id: 'ref-1' });
    expect(mockInvoke).toHaveBeenNthCalledWith(2, 'reject_refinement', { id: 'ref-1' });
  });
});

describe('repair recovery bridge', () => {
  it('passes the exact review id and preserves a nullable response', async () => {
    mockInvoke.mockResolvedValue(null);

    await expect(tauri.repairRecovery('review/1')).resolves.toBeNull();

    expect(mockInvoke).toHaveBeenCalledWith('repair_recovery', {
      reviewId: 'review/1',
    });
  });
});

// --- Additional wrappers for coverage ---

describe('reindex', () => {
  it('calls invoke', async () => {
    await tauri.reindex();
    expect(mockInvoke).toHaveBeenCalledWith('reindex');
  });
});

describe('listIndexedFiles', () => {
  it('calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listIndexedFiles();
    expect(mockInvoke.mock.calls).toEqual([['list_indexed_files']]);
  });

  it('passes the supplied canonical Space name without broadening blank scope', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listIndexedFiles('專案 & R+D');
    await tauri.listIndexedFiles('');
    expect(mockInvoke.mock.calls).toEqual([
      ['list_indexed_files', { space: '專案 & R+D' }],
      ['list_indexed_files', { space: '' }],
    ]);
  });

  it('returns native scope errors to the caller', async () => {
    mockInvoke.mockRejectedValue('unknown space: missing');
    await expect(tauri.listIndexedFiles('missing')).rejects.toBe('unknown space: missing');
  });
});

describe('deleteBulk', () => {
  it('maps sourceId to source_id', async () => {
    await tauri.deleteBulk([{ source: 's1', sourceId: 'id1' }]);
    expect(mockInvoke).toHaveBeenCalledWith('delete_bulk', {
      items: [{ source: 's1', source_id: 'id1' }],
    });
  });
});

describe('openFile', () => {
  it('strips file:// prefix', async () => {
    await tauri.openFile('file:///tmp/test.txt');
    expect(mockInvoke).toHaveBeenCalledWith('open_file', { path: '/tmp/test.txt' });
  });

  it('passes non-prefixed paths directly', async () => {
    await tauri.openFile('/tmp/test.txt');
    expect(mockInvoke).toHaveBeenCalledWith('open_file', { path: '/tmp/test.txt' });
  });
});

describe('getChunks', () => {
  it('calls invoke with source and sourceId', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.getChunks('local_files', 'doc1');
    expect(mockInvoke.mock.calls).toEqual([['get_chunks', { source: 'local_files', sourceId: 'doc1' }]]);
  });

  it('preserves source identity and includes the Space for previews', async () => {
    mockInvoke.mockResolvedValue([]);
    const sourceId = 'https://example.com/post?q=a&lang=zh#part';
    await tauri.getChunks('webpage', sourceId, '專案 & R+D');
    await tauri.getChunks('file', 'doc1', '');
    expect(mockInvoke.mock.calls).toEqual([
      ['get_chunks', { source: 'webpage', sourceId, space: '專案 & R+D' }],
      ['get_chunks', { source: 'file', sourceId: 'doc1', space: '' }],
    ]);
  });
});

describe('updateChunk', () => {
  it('calls invoke with id and content', async () => {
    await tauri.updateChunk('chunk-1', 'updated content');
    expect(mockInvoke).toHaveBeenCalledWith('update_chunk', { id: 'chunk-1', content: 'updated content' });
  });
});

describe('activities', () => {
  it('listActivities calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listActivities();
    expect(mockInvoke).toHaveBeenCalledWith('list_activities');
  });

  it('rebuildActivities calls invoke', async () => {
    mockInvoke.mockResolvedValue(5);
    await tauri.rebuildActivities();
    expect(mockInvoke).toHaveBeenCalledWith('rebuild_activities');
  });
});

describe('getCaptureStats', () => {
  it('calls invoke', async () => {
    mockInvoke.mockResolvedValue({});
    await tauri.getCaptureStats();
    expect(mockInvoke).toHaveBeenCalledWith('get_capture_stats');
  });
});

describe('deleteTag', () => {
  it('passes name', async () => {
    await tauri.deleteTag('old-tag');
    expect(mockInvoke).toHaveBeenCalledWith('delete_tag', { name: 'old-tag' });
  });
});

describe('suggestTags', () => {
  it('passes all args', async () => {
    mockInvoke.mockResolvedValue(['suggested']);
    await tauri.suggestTags('local_files', 'doc1', 12345);
    expect(mockInvoke).toHaveBeenCalledWith('suggest_tags', { source: 'local_files', sourceId: 'doc1', lastModified: 12345 });
  });
});

describe('spaces', () => {
  it('listSpaces calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listSpaces();
    expect(mockInvoke).toHaveBeenCalledWith('list_spaces');
  });

  it('listWorkingOn calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listWorkingOn();
    expect(mockInvoke).toHaveBeenCalledWith('list_working_on');
  });

  it('getSpace passes name', async () => {
    mockInvoke.mockResolvedValue(null);
    await tauri.getSpace('work');
    expect(mockInvoke).toHaveBeenCalledWith('get_space', { name: 'work' });
  });

  it('createSpace passes name and description', async () => {
    mockInvoke.mockResolvedValue({ id: '1', name: 'work', description: 'Work stuff', suggested: false, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0 });
    await tauri.createSpace('work', 'Work stuff');
    expect(mockInvoke).toHaveBeenCalledWith('create_space', { name: 'work', description: 'Work stuff' });
  });

  it('updateSpace passes name, newName and description', async () => {
    mockInvoke.mockResolvedValue({ id: '1', name: 'career', description: 'Career stuff', suggested: false, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0 });
    await tauri.updateSpace('work', 'career', 'Career stuff');
    expect(mockInvoke).toHaveBeenCalledWith('update_space', { name: 'work', newName: 'career', description: 'Career stuff' });
  });

  it('deleteSpace passes only the space name supported by the daemon API', async () => {
    await tauri.deleteSpace('work');
    expect(mockInvoke).toHaveBeenCalledWith('delete_space', { name: 'work' });
  });

  it('moveSpace passes source and destination space names', async () => {
    mockInvoke.mockResolvedValue({ affected: 7 });
    const result = await tauri.moveSpace('Inbox', 'Archive');
    expect(result).toEqual({ affected: 7 });
    expect(mockInvoke).toHaveBeenCalledWith('move_space', { from: 'Inbox', to: 'Archive' });
  });

  it('confirmSpace passes name', async () => {
    await tauri.confirmSpace('work');
    expect(mockInvoke).toHaveBeenCalledWith('confirm_space', { name: 'work' });
  });

});

describe('session snapshots', () => {
  it('getSessionSnapshots passes limit with default', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.getSessionSnapshots();
    expect(mockInvoke).toHaveBeenCalledWith('get_session_snapshots', { limit: 10 });
  });

  it('deleteSnapshot passes snapshotId', async () => {
    await tauri.deleteSnapshot('snap-1');
    expect(mockInvoke).toHaveBeenCalledWith('delete_snapshot', { snapshotId: 'snap-1' });
  });
});

describe('reclassifyMemory', () => {
  it('passes sourceId and memoryType', async () => {
    mockInvoke.mockResolvedValue('new-source-id');
    await tauri.reclassifyMemory('src-1', 'preference');
    expect(mockInvoke).toHaveBeenCalledWith('reclassify_memory_cmd', { sourceId: 'src-1', memoryType: 'preference' });
  });
});

describe('version chain', () => {
  it('getVersionChain passes sourceId', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.getVersionChain('src-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_version_chain_cmd', { sourceId: 'src-1' });
  });
});

describe('revision history', () => {
  it('getMemoryRevisions passes sourceId', async () => {
    mockInvoke.mockResolvedValue({ current_source_id: 'mem-1', chain_depth: 1, entries: [] });
    await tauri.getMemoryRevisions('mem-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_memory_revisions', { sourceId: 'mem-1' });
  });

  it('getPageRevisions passes pageId', async () => {
    mockInvoke.mockResolvedValue({
      page_id: 'page-1',
      current_version: 2,
      user_edited: false,
      stale_reason: null,
      entries: [],
    });
    await tauri.getPageRevisions('page-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_page_revisions', { pageId: 'page-1', includeText: false });
  });

  it('getPageRevisions can ask for each version\'s text', async () => {
    mockInvoke.mockResolvedValue({ page_id: 'page-1', current_version: 2, user_edited: false, entries: [] });
    await tauri.getPageRevisions('page-1', true);
    expect(mockInvoke).toHaveBeenCalledWith('get_page_revisions', { pageId: 'page-1', includeText: true });
  });

  it('listRecentVersionChanges asks for one entry per version', async () => {
    const change = { page_id: 'page-1', title: 'T', version: 2, at: 10, edited_by: 'manual_edit' };
    mockInvoke.mockResolvedValue([change]);
    await expect(tauri.listRecentVersionChanges(100)).resolves.toEqual([change]);
    expect(mockInvoke).toHaveBeenCalledWith('list_recent_version_changes', { limit: 100 });
  });

  it('getPageVersion reads one exact version', async () => {
    mockInvoke.mockResolvedValue({ version: 2, text: 'body' });
    await expect(tauri.getPageVersion('page-1', 2)).resolves.toBe('body');
    expect(mockInvoke).toHaveBeenCalledWith('get_page_version', { page_id: 'page-1', version: 2 });
    mockInvoke.mockResolvedValue({ version: 2, text: null });
    await expect(tauri.getPageVersion('page-1', 2)).resolves.toBeNull();
  });
});

describe('pending revisions', () => {
  it('listPendingRevisions passes default limit', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listPendingRevisions();
    expect(mockInvoke).toHaveBeenCalledWith('list_pending_revisions', { limit: null });
  });

  it('listPendingRevisions passes explicit limit', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listPendingRevisions(25);
    expect(mockInvoke).toHaveBeenCalledWith('list_pending_revisions', { limit: 25 });
  });

  it('acceptPendingRevision passes sourceId', async () => {
    await tauri.acceptPendingRevision('src-1');
    expect(mockInvoke).toHaveBeenCalledWith('accept_pending_revision', { sourceId: 'src-1' });
  });

  it('dismissPendingRevision passes sourceId', async () => {
    await tauri.dismissPendingRevision('src-1');
    expect(mockInvoke).toHaveBeenCalledWith('dismiss_pending_revision', { sourceId: 'src-1' });
  });

  it('getPendingRevision passes sourceId', async () => {
    mockInvoke.mockResolvedValue(null);
    await tauri.getPendingRevision('src-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_pending_revision', { sourceId: 'src-1' });
  });
});

describe('entity operations', () => {
  it('listEntities passes filters with null defaults', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listEntities();
    expect(mockInvoke).toHaveBeenCalledWith('list_entities_cmd', { entityType: null, domain: null });
  });

  it('deleteEntity passes entityId', async () => {
    await tauri.deleteEntity('e1');
    expect(mockInvoke).toHaveBeenCalledWith('delete_entity_cmd', { entityId: 'e1' });
  });

  it('confirmEntity passes entityId and confirmed', async () => {
    await tauri.confirmEntity('e1', true);
    expect(mockInvoke).toHaveBeenCalledWith('confirm_entity_cmd', { entityId: 'e1', confirmed: true });
  });

  it('changeEntityType passes the selected canonical type', async () => {
    await tauri.changeEntityType('e1', 'person');
    expect(mockInvoke).toHaveBeenCalledWith('change_entity_type_cmd', { entityId: 'e1', entityType: 'person' });
  });

  it('getKnowledgeGraph reads the whole graph in one call and back-fills entity domain', async () => {
    mockInvoke.mockResolvedValue({
      entities: [{ id: 'e1', name: 'Alice', space: 'Work' }],
      relations: [{ id: 'r1', from_entity: 'e1', to_entity: 'e2', relation_type: 'knows', source_agent: null, created_at: 1 }],
      memories: [{ source_id: 'm1', title: 'A memory', memory_type: 'fact', space: null, confirmed: true, last_modified: 2 }],
      memory_links: [{ memory_id: 'm1', entity_id: 'e1' }],
    });
    const graph = await tauri.getKnowledgeGraph();
    expect(mockInvoke).toHaveBeenCalledWith('get_knowledge_graph_cmd');
    // Same legacy back-fill listEntities does, so callers can read `domain`.
    expect(graph.entities[0].domain).toBe('Work');
    expect(graph.relations).toHaveLength(1);
    expect(graph.memories[0].source_id).toBe('m1');
    expect(graph.memory_links).toEqual([{ memory_id: 'm1', entity_id: 'e1' }]);
  });
});

describe('listPinnedMemories', () => {
  it('calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listPinnedMemories();
    expect(mockInvoke).toHaveBeenCalledWith('list_pinned_memories');
  });
});

describe('setAvatar', () => {
  it('passes sourcePath', async () => {
    mockInvoke.mockResolvedValue('/path/to/avatar.png');
    await tauri.setAvatar('/tmp/photo.jpg');
    expect(mockInvoke).toHaveBeenCalledWith('set_avatar', { sourcePath: '/tmp/photo.jpg' });
  });
});

describe('updateProfile', () => {
  it('passes all args with null defaults', async () => {
    await tauri.updateProfile('p1', 'Lucian', 'Lux');
    expect(mockInvoke).toHaveBeenCalledWith('update_profile', {
      id: 'p1',
      name: 'Lucian',
      display_name: 'Lux',
      email: null,
      bio: null,
      avatar_path: null,
    });
  });
});

describe('getAgent', () => {
  it('passes name', async () => {
    mockInvoke.mockResolvedValue(null);
    await tauri.getAgent('claude');
    expect(mockInvoke).toHaveBeenCalledWith('get_agent', { name: 'claude' });
  });
});

describe('updateAgent', () => {
  it('passes name and updates with null defaults', async () => {
    await tauri.updateAgent('claude', { enabled: true, trustLevel: 'full' });
    expect(mockInvoke).toHaveBeenCalledWith('update_agent', {
      name: 'claude',
      agent_type: null,
      description: null,
      enabled: true,
      trust_level: 'full',
      display_name: null,
    });
  });
});

describe('connectSource and disconnectSource', () => {
  it('connectSource passes sourceName', async () => {
    await tauri.connectSource('local_files');
    expect(mockInvoke).toHaveBeenCalledWith('connect_source', { sourceName: 'local_files' });
  });

  it('disconnectSource passes sourceName', async () => {
    await tauri.disconnectSource('local_files');
    expect(mockInvoke).toHaveBeenCalledWith('disconnect_source', { sourceName: 'local_files' });
  });
});

describe('syncSource', () => {
  it('passes sourceName', async () => {
    await tauri.syncSource('local_files');
    expect(mockInvoke).toHaveBeenCalledWith('sync_source', { sourceName: 'local_files' });
  });
});

describe('listSources', () => {
  it('calls invoke', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.listSources();
    expect(mockInvoke).toHaveBeenCalledWith('list_sources');
  });
});

describe('setSourcePin', () => {
  it('omits onlyIfUnset entirely when it is not asked for', async () => {
    // Every caller that predates the flag must put the same arguments on the
    // wire as before, so an older daemon sees a request it already understands.
    await tauri.setSourcePin('on_device', null);
    expect(mockInvoke).toHaveBeenCalledWith('set_source_pin', {
      everydaySource: 'on_device',
      synthesisSource: null,
    });
    expect(mockInvoke.mock.calls[0][1]).not.toHaveProperty('onlyIfUnset');
  });

  it('omits it when passed false, not just when left off', async () => {
    await tauri.setSourcePin('anthropic', 'anthropic', false);
    expect(mockInvoke.mock.calls[0][1]).not.toHaveProperty('onlyIfUnset');
  });

  it('sends onlyIfUnset when filling blanks', async () => {
    await tauri.setSourcePin('on_device', 'on_device', true);
    expect(mockInvoke).toHaveBeenCalledWith('set_source_pin', {
      everydaySource: 'on_device',
      synthesisSource: 'on_device',
      onlyIfUnset: true,
    });
  });
});

describe('setDocumentSpace', () => {
  it('passes all args', async () => {
    await tauri.setDocumentSpace('local_files', 'doc1', 'space-1');
    expect(mockInvoke).toHaveBeenCalledWith('set_document_space', { source: 'local_files', sourceId: 'doc1', spaceId: 'space-1' });
  });
});

describe('getSnapshotCaptures', () => {
  it('passes snapshotId', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.getSnapshotCaptures('snap-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_snapshot_captures', { snapshotId: 'snap-1' });
  });
});

describe('getSnapshotCapturesWithContent', () => {
  it('passes snapshotId', async () => {
    mockInvoke.mockResolvedValue([]);
    await tauri.getSnapshotCapturesWithContent('snap-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_snapshot_captures_with_content', { snapshotId: 'snap-1' });
  });
});

describe('getEntityDetail', () => {
  it('passes entityId', async () => {
    mockInvoke.mockResolvedValue({ entity: {}, observations: [], relations: [] });
    await tauri.getEntityDetail('e1');
    expect(mockInvoke).toHaveBeenCalledWith('get_entity_detail_cmd', { entityId: 'e1' });
  });
});

describe('updateObservation', () => {
  it('passes observationId and content', async () => {
    await tauri.updateObservation('obs1', 'new content');
    expect(mockInvoke).toHaveBeenCalledWith('update_observation_cmd', { observationId: 'obs1', content: 'new content' });
  });
});

describe('deleteObservation', () => {
  it('passes observationId', async () => {
    await tauri.deleteObservation('obs1');
    expect(mockInvoke).toHaveBeenCalledWith('delete_observation_cmd', { observationId: 'obs1' });
  });
});

describe('confirmObservation', () => {
  it('passes observationId and confirmed', async () => {
    await tauri.confirmObservation('obs1', true);
    expect(mockInvoke).toHaveBeenCalledWith('confirm_observation_cmd', { observationId: 'obs1', confirmed: true });
  });
});

describe('getMemoryStats', () => {
  it('calls invoke', async () => {
    mockInvoke.mockResolvedValue({ total: 0, new_today: 0, confirmed: 0, domains: [] });
    await tauri.getMemoryStats();
    expect(mockInvoke).toHaveBeenCalledWith('get_memory_stats_cmd');
  });
});

describe('page domain compatibility', () => {
  const pageFromWenlanTypes = {
    id: 'page-1',
    title: 'Page',
    summary: null,
    content: 'Body',
    entity_id: null,
    space: 'work',
    source_memory_ids: [],
    version: 1,
    status: 'active',
    created_at: '2026-06-25T00:00:00Z',
    last_compiled: '2026-06-25T00:00:00Z',
    last_modified: '2026-06-25T00:00:00Z',
  };

  it('maps getPage space to domain', async () => {
    mockInvoke.mockResolvedValue(pageFromWenlanTypes);
    const page = await tauri.getPage('page-1');
    expect(mockInvoke).toHaveBeenCalledWith('get_page', { id: 'page-1' });
    expect(page?.domain).toBe('work');
  });

  it('maps searchPages space to domain', async () => {
    mockInvoke.mockResolvedValue([pageFromWenlanTypes]);
    const pages = await tauri.searchPages('query', 3);
    expect(mockInvoke).toHaveBeenCalledWith('search_pages', { query: 'query', limit: 3 });
    expect(pages[0].domain).toBe('work');
  });

  it('maps listPages space to domain', async () => {
    mockInvoke.mockResolvedValue([pageFromWenlanTypes]);
    const pages = await tauri.listPages('active', 'work', 10, 2);
    expect(mockInvoke).toHaveBeenCalledWith('list_pages', {
      status: 'active',
      domain: 'work',
      limit: 10,
      offset: 2,
    });
    expect(pages[0].domain).toBe('work');
  });

  it('creates an authored Page with normalized content and optional Space', async () => {
    mockInvoke.mockResolvedValue({ id: 'page-new', attached_to: null });

    const result = await tauri.createPage({
      title: '  A durable note  ',
      content: '  Source-backed body  ',
      space: '   ',
    });

    expect(mockInvoke).toHaveBeenCalledWith('create_page', {
      title: 'A durable note',
      content: 'Source-backed body',
      space: null,
    });
    expect(result).toEqual({ id: 'page-new', attached_to: null, warnings: [] });
  });

  it('deletes a Page through the exact desktop command contract', async () => {
    await tauri.deletePage('page-delete-me');

    expect(mockInvoke).toHaveBeenCalledWith('delete_page', { id: 'page-delete-me' });
  });
});

describe("updatePage", () => {
  it("sends exact source, CAS version, caller, and operation identity", async () => {
    const outcome: tauri.UpdatePageOutcome = { outcome: "saved" };
    mockInvoke.mockResolvedValue(outcome);
    const input: tauri.UpdatePageInput = {
      id: "page-1",
      content: "  # Exact source\r\n\r\nBody  \r\n",
      expectedVersion: 7,
      callerId: "wenlan-app",
      operationId: "operation-123",
    };

    await expect(tauri.updatePage(input)).resolves.toEqual(outcome);
    expect(mockInvoke).toHaveBeenCalledWith("update_page", input);
  });

  it("returns the typed daemon-upgrade outcome with camelCase version fields", async () => {
    const outcome: tauri.UpdatePageOutcome = {
      outcome: "upgrade_required",
      reportedVersion: "0.14.0",
      requiredFloor: "0.14.1",
    };
    mockInvoke.mockResolvedValue(outcome);

    await expect(
      tauri.updatePage({
        id: "page-1",
        content: "# Draft\n",
        expectedVersion: 7,
        callerId: "wenlan-app",
        operationId: "operation-upgrade",
      }),
    ).resolves.toEqual(outcome);
  });
});

describe("recordPageEditorDiagnostic", () => {
  it("sends only the content-free daemon floor diagnostic fields", async () => {
    await tauri.recordPageEditorDiagnostic({
      event: "daemon_floor_blocked",
      reportedVersion: "0.13.9",
      requiredFloor: "0.14.0",
    });

    expect(mockInvoke).toHaveBeenCalledWith("record_page_editor_diagnostic", {
      event: "daemon_floor_blocked",
      reportedVersion: "0.13.9",
      requiredFloor: "0.14.0",
    });
  });
});

describe('Page draft lifecycle wrappers', () => {
  const draftPage: tauri.Page = {
    id: 'draft-1',
    title: '  Working title  ',
    summary: null,
    content: '  body whitespace stays  \n',
    entity_id: null,
    domain: null,
    space: null,
    source_memory_ids: [],
    version: 3,
    status: 'draft',
    created_at: '2026-07-16T00:00:00Z',
    last_compiled: '2026-07-16T00:00:00Z',
    last_modified: '2026-07-16T00:00:00Z',
  };

  it('creates a partial draft without trimming title or body and normalizes blank Space', async () => {
    mockInvoke.mockResolvedValue(draftPage);

    await expect(tauri.createPageDraft({
      clientDraftId: 'page_client-1',
      title: '  Working title  ',
      content: '  body whitespace stays  \n',
      space: '   ',
    })).resolves.toMatchObject({ id: 'draft-1', domain: null });

    expect(mockInvoke).toHaveBeenCalledWith('create_page_draft', {
      clientDraftId: 'page_client-1',
      title: '  Working title  ',
      content: '  body whitespace stays  \n',
      space: null,
    });
  });

  it('updates through Tauri camelCase args while preserving draft whitespace', async () => {
    mockInvoke.mockResolvedValue({ ...draftPage, version: 4, space: 'Wenlan' });

    await tauri.updatePageDraft({
      id: 'draft-1',
      expectedVersion: 3,
      title: '  revised  ',
      content: '\n  revised body  \n',
      space: '  Wenlan  ',
    });

    expect(mockInvoke).toHaveBeenCalledWith('update_page_draft', {
      id: 'draft-1',
      expectedVersion: 3,
      title: '  revised  ',
      content: '\n  revised body  \n',
      space: 'Wenlan',
    });
  });

  it('publishes and discards through versioned camelCase args', async () => {
    mockInvoke.mockResolvedValueOnce({ ...draftPage, version: 4, status: 'active' });
    await expect(tauri.publishPageDraft({ id: 'draft-1', expectedVersion: 3 }))
      .resolves.toMatchObject({ id: 'draft-1', status: 'active' });
    expect(mockInvoke).toHaveBeenLastCalledWith('publish_page_draft', {
      id: 'draft-1',
      expectedVersion: 3,
    });

    mockInvoke.mockResolvedValueOnce(undefined);
    await expect(tauri.discardPageDraft({ id: 'draft-1', expectedVersion: 4 }))
      .resolves.toBeUndefined();
    expect(mockInvoke).toHaveBeenLastCalledWith('discard_page_draft', {
      id: 'draft-1',
      expectedVersion: 4,
    });
  });

  it.each([
    [
      '{"code":"draft_version_conflict","error":"stale","current_version":7}',
      { code: 'draft_version_conflict', currentVersion: 7 },
    ],
    [
      new Error('HTTP POST /api/pages/drafts/draft-1/publish returned 409 Conflict: {"code":"page_title_conflict","error":"exists","existing_page_id":"page-9","existing_page_title":"Existing"}'),
      {
        code: 'page_title_conflict',
        existingPageId: 'page-9',
        existingPageTitle: 'Existing',
      },
    ],
    [
      '{"code":"page_draft_not_found","error":"gone"}',
      { code: 'page_draft_not_found' },
    ],
    [
      '{"code":"page_draft_id_conflict","error":"collision"}',
      { code: 'page_draft_id_conflict' },
    ],
  ])('preserves structured daemon conflicts from a string/Error.message boundary', async (rejection, expected) => {
    mockInvoke.mockRejectedValue(rejection);

    const promise = tauri.publishPageDraft({ id: 'draft-1', expectedVersion: 3 });

    await expect(promise).rejects.toBeInstanceOf(tauri.PageDraftApiError);
    await expect(promise).rejects.toMatchObject(expected);
  });
});

describe('session wrappers', () => {
  it('getSessionDetail asks for one session by id', async () => {
    mockInvoke.mockResolvedValue(null);

    await expect(tauri.getSessionDetail('ses_1')).resolves.toBeNull();

    expect(mockInvoke).toHaveBeenCalledWith('get_session_detail', { sessionId: 'ses_1' });
  });

  it('getPageSessions unwraps the sessions list and tolerates an empty answer', async () => {
    const entry = {
      via: 'wrote',
      session: { id: 'ses_1', tool: 'codex', external_id: 'x', first_write_at: 1, last_write_at: 2 },
    };
    mockInvoke.mockResolvedValueOnce({ sessions: [entry] });
    await expect(tauri.getPageSessions('page-1')).resolves.toEqual([entry]);
    expect(mockInvoke).toHaveBeenCalledWith('get_page_sessions', { pageId: 'page-1' });

    mockInvoke.mockResolvedValueOnce(null);
    await expect(tauri.getPageSessions('page-1')).resolves.toEqual([]);
  });
});

describe('page links wrappers', () => {
  it('getPageLinks invokes the daemon page link command', async () => {
    mockInvoke.mockResolvedValue({ outbound: [], inbound: [] });

    await tauri.getPageLinks('page-1');

    expect(mockInvoke).toHaveBeenCalledWith('get_page_links', { pageId: 'page-1' });
  });

  it('setPageReviewRequired invokes the review lock command', async () => {
    mockInvoke.mockResolvedValue({ page_id: 'page-1', review_required: true });

    await tauri.setPageReviewRequired('page-1', true);

    expect(mockInvoke).toHaveBeenCalledWith('set_page_review_required', { pageId: 'page-1', required: true });
  });

  it('the note basis wrappers invoke their commands with camelCase arguments', async () => {
    mockInvoke.mockResolvedValue({});

    await tauri.markPageBasis('page-1', 'basis-1');
    expect(mockInvoke).toHaveBeenLastCalledWith('mark_page_basis', { pageId: 'page-1', basisPageId: 'basis-1' });

    await tauri.unmarkPageBasis('page-1', 'basis-1');
    expect(mockInvoke).toHaveBeenLastCalledWith('unmark_page_basis', { pageId: 'page-1', basisPageId: 'basis-1' });

    await tauri.confirmPageBasis('page-1', 'basis-1', 4);
    expect(mockInvoke).toHaveBeenLastCalledWith('confirm_page_basis', {
      pageId: 'page-1',
      basisPageId: 'basis-1',
      version: 4,
    });

    await tauri.getPageBasisDiff('page-1', 'basis-1');
    expect(mockInvoke).toHaveBeenLastCalledWith('get_page_basis_diff', { pageId: 'page-1', basisPageId: 'basis-1' });

    await tauri.listBasisPending('space-a');
    expect(mockInvoke).toHaveBeenLastCalledWith('list_basis_pending', { space: 'space-a' });

    await tauri.listBasisPending();
    expect(mockInvoke).toHaveBeenLastCalledWith('list_basis_pending', { space: null });
  });

  it('the code basis wrappers invoke their commands with only the locator fields', async () => {
    mockInvoke.mockResolvedValue(undefined);
    const row = {
      repo_root: '/repo',
      path: 'src/lib.rs',
      line_start: 10,
      line_end: 20,
      state: 'pending' as const,
      changed_at: 5,
    };
    const locator = { repo_root: '/repo', path: 'src/lib.rs', line_start: 10, line_end: 20 };

    await tauri.listCodeBasisPending('space-a');
    expect(mockInvoke).toHaveBeenLastCalledWith('list_code_basis_pending', { space: 'space-a' });

    await tauri.listCodeBasisPending();
    expect(mockInvoke).toHaveBeenLastCalledWith('list_code_basis_pending', { space: null });

    await tauri.confirmPageCodeBasis('page-1', row);
    expect(mockInvoke).toHaveBeenLastCalledWith('confirm_page_code_basis', { pageId: 'page-1', locator });

    await tauri.removePageCodeBasis('page-1', row);
    expect(mockInvoke).toHaveBeenLastCalledWith('remove_page_code_basis', { pageId: 'page-1', locator });

    await tauri.getPageCodeBasisLines('page-1', row, 50);
    expect(mockInvoke).toHaveBeenLastCalledWith('get_page_code_basis_lines', { pageId: 'page-1', locator, extra: 50 });
  });

  it('updatePage forwards the basis to confirm', async () => {
    mockInvoke.mockResolvedValue({ outcome: 'saved', basisConfirm: 'confirmed' });

    await tauri.updatePage({
      id: 'page-1',
      content: 'text',
      expectedVersion: 2,
      callerId: 'wenlan-app',
      operationId: 'op',
      confirmBasis: { basis_page_id: 'basis-1', version: 5 },
    });

    expect(mockInvoke).toHaveBeenCalledWith(
      'update_page',
      expect.objectContaining({
        confirmBasis: { basis_page_id: 'basis-1', version: 5 },
      }),
    );
  });

  it('listOrphanLinks invokes the daemon orphan link command with minCount', async () => {
    mockInvoke.mockResolvedValue({ min_count: 2, orphan_labels: [] });

    await tauri.listOrphanLinks(2);

    expect(mockInvoke).toHaveBeenCalledWith('list_orphan_links', { minCount: 2 });
  });
});

describe('distillReview', () => {
  it('distillReview invokes the review command without target or force args', async () => {
    const payload: tauri.DistillReviewResponse = {
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    };
    mockInvoke.mockResolvedValue(payload);

    const result = await tauri.distillReview();

    expect(result).toEqual(payload);
    expect(mockInvoke).toHaveBeenCalledWith('distill_review');
  });
});

describe('redistillPage', () => {
  it('invokes the page-specific re-distill command with only pageId', async () => {
    const payload: tauri.PageRedistillResponse = {
      status: 'skipped',
      updated: false,
      hint: 'page re-distill needs an LLM in the daemon',
    };
    mockInvoke.mockResolvedValue(payload);

    const result = await tauri.redistillPage('page-refresh');

    expect(result).toEqual(payload);
    expect(mockInvoke).toHaveBeenCalledWith('redistill_page', { pageId: 'page-refresh' });
  });
});

describe("daemonMeetsFloor", () => {
  it("rejects the live 0.9.5 daemon (below floor)", () => {
    expect(daemonMeetsFloor("0.9.5")).toBe(false);
  });
  it("accepts stable versions exactly at the floor and above", () => {
    expect(daemonMeetsFloor("0.10.0")).toBe(true);
    expect(daemonMeetsFloor("0.10.1")).toBe(true);
    expect(daemonMeetsFloor("0.11.0")).toBe(true);
    expect(daemonMeetsFloor("1.0.0")).toBe(true);
    expect(daemonMeetsFloor("0.14.0+build.7", "0.14.0")).toBe(true);
  });
  it("rejects prereleases even when their numeric core reaches the floor", () => {
    expect(daemonMeetsFloor("0.14.0-alpha.1", "0.14.0")).toBe(false);
    expect(daemonMeetsFloor("0.14.0-rc.1", "0.14.0")).toBe(false);
    expect(daemonMeetsFloor("0.15.0-beta.1", "0.14.0")).toBe(false);
  });
  it("matches Rust by rejecting decorated or whitespace-padded SemVer", () => {
    expect(daemonMeetsFloor("v0.14.1", "0.14.1")).toBe(false);
    expect(daemonMeetsFloor(" 0.14.1", "0.14.1")).toBe(false);
    expect(daemonMeetsFloor("0.14.1 ", "0.14.1")).toBe(false);
    expect(daemonMeetsFloor("0.14.1+build.7", "0.14.1")).toBe(true);
  });
  it("fails closed for malformed, partial, or missing versions", () => {
    expect(daemonMeetsFloor("", "0.14.0")).toBe(false);
    expect(daemonMeetsFloor("not-a-version", "0.14.0")).toBe(false);
    expect(daemonMeetsFloor("0.14", "0.14.0")).toBe(false);
    expect(daemonMeetsFloor(null, "0.14.0")).toBe(false);
    expect(daemonMeetsFloor(undefined, "0.14.0")).toBe(false);
  });
  it("preserves a generic exact floor parameter", () => {
    expect(daemonMeetsFloor("0.12.9", "0.13.0")).toBe(false);
    expect(daemonMeetsFloor("0.13.0", "0.13.0")).toBe(true);
  });
});

describe("daemonErrorMessage", () => {
  it("pulls the daemon's sentence out of a rejected command string", () => {
    expect(
      tauri.daemonErrorMessage(
        "HTTP POST /api/memory/revision/mem_1/accept returned 409 Conflict: "
        + '{"error":"page revision card mem_1 for page page_a was staged before '
        + 'source-revision fencing; it has been discarded and the page re-queued"}',
      ),
    ).toBe(
      "page revision card mem_1 for page page_a was staged before "
      + "source-revision fencing; it has been discarded and the page re-queued",
    );
  });

  it("reads an Error's message the same way as a raw string rejection", () => {
    expect(
      tauri.daemonErrorMessage(new Error('returned 409 Conflict: {"error":"stale card"}')),
    ).toBe("stale card");
  });

  it("returns null when the rejection carries no daemon body", () => {
    // A transport failure never reaches a route, so the caller keeps its own
    // wording rather than showing the reader a socket error.
    expect(tauri.daemonErrorMessage("HTTP POST /api/x: connection refused")).toBeNull();
    expect(tauri.daemonErrorMessage("returned 500: {not json")).toBeNull();
    expect(tauri.daemonErrorMessage('returned 500: {"error":"  "}')).toBeNull();
    expect(tauri.daemonErrorMessage('returned 500: {"detail":"no error key"}')).toBeNull();
    expect(tauri.daemonErrorMessage(undefined)).toBeNull();
  });
});

describe('getDaemonVersionStatus', () => {
  it('calls invoke with no args', async () => {
    mockInvoke.mockResolvedValue({
      daemon: '0.18.1',
      app: '0.18.2',
      matched: false,
      owner: 'launchd',
      program: null,
    });
    const status = await tauri.getDaemonVersionStatus();
    expect(mockInvoke).toHaveBeenCalledWith('daemon_version_status');
    expect(status.matched).toBe(false);
  });
});

describe('restartDaemon', () => {
  it('calls invoke with no args and resolves with the new version', async () => {
    mockInvoke.mockResolvedValue('0.18.2');
    await expect(tauri.restartDaemon()).resolves.toBe('0.18.2');
    expect(mockInvoke).toHaveBeenCalledWith('restart_daemon');
  });
});

 describe("repairResumeRuntime", () => {
  it("forwards only the exact repair authority to the native owner", async () => {
    const request = { apply: { manifest_id: "repair-1", approved_manifest_digest: "a".repeat(64), approval: "approved" }, verification_receipt_digest: "b".repeat(64) };
    await tauri.repairResumeRuntime(request);
    expect(mockInvoke).toHaveBeenCalledWith("repair_resume_runtime", { request });
  });
});

describe("physical folder bridge", () => {
  it("passes real root-relative destinations and move replay identity unchanged", async () => {
    mockInvoke.mockResolvedValueOnce({ folders: [{ path: "Work", parent_path: "", name: "Work" }], truncated: false });
    await expect(tauri.knowledgeFoldersList()).resolves.toMatchObject({ truncated: false });
    mockInvoke.mockResolvedValueOnce({ path: "Work/Research" });
    await tauri.knowledgeFolderCreate("Work", "Research");
    mockInvoke.mockResolvedValueOnce({ path: "Work/Study" });
    await tauri.knowledgeFolderRename("Work/Research", "Study");
    mockInvoke.mockRejectedValueOnce('HTTP 409: {"error":"no","code":"folder_has_pages","pages":3}');
    const refused = await tauri.knowledgeFolderDelete("Work", false).catch((error: unknown) => error);
    expect([tauri.folderPageCount(refused), tauri.folderPageCount(new Error("other"))]).toEqual([3, null]);
    mockInvoke.mockResolvedValueOnce({ storage_path: "Work/Research/real-name.md" });
    await expect(tauri.pageMove("note", "real-name.md", "Work/Research", "move-id")).resolves.toEqual({ storage_path: "Work/Research/real-name.md" });
    expect(mockInvoke.mock.calls).toEqual([
      ["knowledge_folders_list"],
      ["knowledge_folder_create", { parentPath: "Work", name: "Research" }],
      ["knowledge_folder_rename", { path: "Work/Research", name: "Study" }],
      ["knowledge_folder_delete", { path: "Work", archivePages: false }],
      ["page_move", { id: "note", expectedStoragePath: "real-name.md", folderPath: "Work/Research", operationId: "move-id" }],
    ]);
  });
  it("retains draft folder intent and honest pending projection without passing it into updates", async () => {
    mockInvoke.mockResolvedValue({ id: "draft", status: "draft", folder_path: "Work", storage_path: null, projection_status: "pending" });
    const snapshot = { title: "Draft", content: "Text", space: "Personal" };
    const draft = await tauri.createPageDraft({ clientDraftId: "draft", folderPath: "Work", ...snapshot });
    expect(draft).toMatchObject({ folder_path: "Work", storage_path: null, projection_status: "pending" });
    expect(mockInvoke).toHaveBeenLastCalledWith("create_page_draft", { clientDraftId: "draft", folderPath: "Work", ...snapshot });
    await tauri.updatePageDraft({ id: "draft", expectedVersion: 1, ...snapshot });
    expect(mockInvoke).toHaveBeenLastCalledWith("update_page_draft", { id: "draft", expectedVersion: 1, ...snapshot });
  });
});

describe('restorePage', () => {
  it('sends the expected version and optional title to the restore command', async () => {
    mockInvoke.mockResolvedValue({ id: 'p1', title: 'New', version: 4, status: 'active', projection_status: 'synced' });
    await expect(tauri.restorePage('p1', 3, 'New')).resolves.toMatchObject({ version: 4 });
    expect(mockInvoke).toHaveBeenCalledWith('restore_page', { id: 'p1', expectedVersion: 3, title: 'New' });
  });

  it('turns a daemon refusal into a typed error by its code', async () => {
    mockInvoke.mockRejectedValue(
      'HTTP POST /api/pages/p1/restore returned 409 Conflict: {"code":"page_title_taken","error":"page title already exists","current_version":3}',
    );
    const error = await tauri.restorePage('p1', 3).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(tauri.RestorePageApiError);
    expect(error).toMatchObject({ code: 'page_title_taken', currentVersion: 3 });
  });

  it('leaves other failures untouched', async () => {
    mockInvoke.mockRejectedValue('HTTP POST /api/pages/p1/restore returned 404 Not Found: {"error":"page not found"}');
    await expect(tauri.restorePage('p1', 3)).rejects.toBe(
      'HTTP POST /api/pages/p1/restore returned 404 Not Found: {"error":"page not found"}',
    );
    expect(tauri.parseRestorePageError('daemon offline')).toBeNull();
  });
});
