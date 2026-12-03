<?php

declare(strict_types=1);

namespace App\Core\Admin;

use App\Core\Actor;
use App\Core\Admin\Data\AppealDetail;
use App\Core\Admin\Data\Ban;
use App\Core\Admin\Data\BlockedHash;
use App\Core\Admin\Data\CollectionDetail;
use App\Core\Admin\Data\CoreAuditEntry;
use App\Core\Admin\Data\Flag;
use App\Core\Admin\Data\Job;
use App\Core\Admin\Data\ModStats;
use App\Core\Admin\Data\PasteDetail;
use App\Core\Admin\Data\Report;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Collection;
use App\Core\Data\Comment;
use App\Core\Data\Json;
use App\Core\Data\Note;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoSet;
use App\Core\Data\Restriction;
use App\Core\Ids;
use InvalidArgumentException;

final readonly class Moderation
{
    public const PAGE_SIZE = 50;

    public const PASTE_ACTIONS = ['hide', 'remove', 'restore', 'block', 'purge', 'ban-creator', 'pin', 'unpin'];

    public const COMMENT_ACTIONS = ['hide', 'restore', 'delete'];

    public const COLLECTION_ACTIONS = ['hide', 'restore', 'remove'];

    public const REPORT_RESOLUTIONS = ['resolved', 'dismissed'];

    public const FLAG_RESOLUTIONS = ['confirmed', 'dismissed'];

    public const APPEAL_DECISIONS = ['grant', 'deny'];

    public const REASON_MAX = 500;

    public const NOTE_MAX = 2000;

    public const MAX_COLLECTION_PAGE = 10;

    public function __construct(private CoreClient $core) {}

    public function stats(Actor $actor): ModStats
    {
        return ModStats::fromArray($this->read($this->core->get('/mod/stats', [], $actor)));
    }

    /** @return Page<PasteMeta> */
    public function pastes(Actor $actor, ?string $status, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ($status === null ? [] : ['status' => $status]);

        return Page::fromArray($this->read($this->core->get('/mod/pastes', $query, $actor)), PasteMeta::listFrom(...));
    }

    public function paste(Actor $actor, string $id): PasteDetail
    {
        return PasteDetail::fromArray($this->read($this->core->get('/mod/pastes/'.Ids::paste($id), [], $actor)));
    }

    /** @param array<string, mixed> $body */
    public function pasteAction(Actor $actor, string $id, string $action, array $body): CoreResponse
    {
        if (! in_array($action, self::PASTE_ACTIONS, true) || (array_key_exists('reason', $body) && (! is_string($body['reason']) || self::reason($body['reason']) !== $body['reason']))) {
            throw new InvalidArgumentException('Unknown paste moderation.');
        }

        return $this->core->post('/mod/pastes/'.Ids::paste($id).'/'.$action, $body, $actor);
    }

    /** @return list<Comment> */
    public function comments(Actor $actor, string $pasteId): array
    {
        $response = $this->core->get('/pastes/'.Ids::paste($pasteId).'/comments', ['limit' => 100], $actor);
        if ($response->status === 404 || $response->status === 410) {
            return [];
        }

        return Comment::listFrom(Json::list($this->read($response), 'items'));
    }

    public function commentAction(Actor $actor, string $id, string $action, string $reason): CoreResponse
    {
        if (! in_array($action, self::COMMENT_ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown comment moderation.');
        }

        return $this->core->post('/mod/comments/'.Ids::uuid($id).'/'.$action, ['reason' => self::reason($reason)], $actor);
    }

    /** @return Page<Report> */
    public function reports(Actor $actor, string $status, ?string $after, ?string $target = null, int $limit = 0): Page
    {
        $query = $this->pageQuery($after) + ['status' => $status];
        if ($target !== null && in_array($target, Report::TARGETS, true)) {
            $query['target'] = $target;
        }
        if ($limit > 0) {
            $query['limit'] = min(100, $limit);
        }

        return Page::fromArray($this->read($this->core->get('/mod/reports', $query, $actor)), Report::listFrom(...));
    }

    /** @return array{report: Report, paste: PasteMeta|null, collection: Collection|null, evidence: list<array<array-key, mixed>>|null} */
    public function report(Actor $actor, string $id): array
    {
        $data = $this->read($this->core->get('/mod/reports/'.Ids::uuid($id), [], $actor));
        $object = Json::object($data, 'report');
        $token = $data['review_token'] ?? $object['review_token'] ?? null;
        $report = Report::fromArray($object, is_string($token) ? $token : null);
        $collection = $data['collection'] ?? null;

        $evidence = null;
        if (($data['evidence'] ?? null) !== null) {
            $items = Json::list($data, 'evidence');
            if ($report->convId === null || $items === [] || count($items) > 10) {
                throw CoreUnavailable::malformed('evidence');
            }
            $evidence = [];
            foreach ($items as $item) {
                $entry = Json::asObject($item, 'evidence');
                Json::bool($entry, 'verified');
                Json::int($entry, 'seq', 1);
                $evidence[] = $entry;
            }
        }

        return [
            'report' => $report,
            'paste' => $this->optionalPaste($data),
            'collection' => $collection === null ? null : Collection::fromArray(Json::asObject($collection, 'collection')),
            'evidence' => $evidence,
        ];
    }

    public function reviewEnvelope(Actor $actor, string $pasteId, string $token): ?string
    {
        $bytes = base64_decode(strtr($token, '-_', '+/'), true);
        if (! is_string($bytes) || mb_strlen($bytes, '8bit') !== 133 || ! str_starts_with($bytes, "DXR2\x01")) {
            return null;
        }
        $envelopeId = rtrim(strtr(base64_encode(mb_substr($bytes, 5, 32, '8bit')), '+/', '-_'), '=');
        $response = $this->core->get('/pastes/'.$pasteId.'/e2e/'.$envelopeId, [], $actor);
        if (! $response->ok()) {
            return null;
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        if ($paste->id !== $pasteId) {
            return null;
        }

        return Json::string($response->json, 'content', '/\A[A-Za-z0-9_-]+\z/', 2_097_152);
    }

    public function reviewPhotoCap(Actor $actor, string $pasteId, string $att): ?string
    {
        $response = $this->core->get('/pastes/'.$pasteId.'/meta', [], $actor);
        if (! $response->ok()) {
            return null;
        }
        $paste = PasteMeta::fromArray(Json::object($response->json, 'paste'));
        $photos = $paste->id === $pasteId ? PhotoSet::from($response->json, $paste) : null;
        if ($photos === null || $photos->world !== PhotoSet::E2E) {
            return null;
        }
        foreach ($photos->items as $item) {
            if ($item->att === $att) {
                return $item->caps['display']['cap'] ?? null;
            }
        }

        return null;
    }

    public function reviewComment(Actor $actor, string $pasteId, string $commentId): ?string
    {
        foreach ($this->comments($actor, $pasteId) as $comment) {
            if ($comment->id === $commentId) {
                return $comment->envelope;
            }
        }

        return null;
    }

    public function resolveReport(Actor $actor, string $id, string $status, string $note): CoreResponse
    {
        if (! in_array($status, self::REPORT_RESOLUTIONS, true)) {
            throw new InvalidArgumentException('Unknown report resolution.');
        }

        return $this->core->post('/mod/reports/'.Ids::uuid($id).'/resolve', ['status' => $status, 'note' => self::note($note)], $actor);
    }

    /** @return Page<Flag> */
    public function flags(Actor $actor, string $status, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ['status' => $status];

        return Page::fromArray($this->read($this->core->get('/mod/flags', $query, $actor)), Flag::listFrom(...));
    }

    /** @return array{flag: Flag, paste: PasteMeta|null} */
    public function flag(Actor $actor, string $id): array
    {
        $data = $this->read($this->core->get('/mod/flags/'.Ids::uuid($id), [], $actor));

        return ['flag' => Flag::fromArray(Json::object($data, 'flag')), 'paste' => $this->optionalPaste($data)];
    }

    public function resolveFlag(Actor $actor, string $id, string $status, string $note): CoreResponse
    {
        if (! in_array($status, self::FLAG_RESOLUTIONS, true)) {
            throw new InvalidArgumentException('Unknown flag resolution.');
        }

        return $this->core->post('/mod/flags/'.Ids::uuid($id).'/resolve', ['status' => $status, 'note' => self::note($note)], $actor);
    }

    /** @return Page<BlockedHash> */
    public function blocklist(Actor $actor, ?string $after): Page
    {
        return Page::fromArray($this->read($this->core->get('/mod/blocklist', $this->pageQuery($after), $actor)), BlockedHash::listFrom(...));
    }

    public function addBlockedHash(Actor $actor, string $kind, string $hash, string $reason): CoreResponse
    {
        return $this->core->post('/mod/blocklist', ['kind' => $kind, 'hash' => $hash, 'reason' => self::reason($reason)], $actor);
    }

    public function removeBlockedHash(Actor $actor, string $id, string $reason): CoreResponse
    {
        return $this->core->post('/mod/blocklist/'.Ids::uuid($id).'/delete', ['reason' => self::reason($reason)], $actor);
    }

    /** @return Page<Ban> */
    public function bans(Actor $actor, ?string $after): Page
    {
        return Page::fromArray($this->read($this->core->get('/mod/bans', $this->pageQuery($after), $actor)), Ban::listFrom(...));
    }

    public function banUser(Actor $actor, string $userId, string $reason): CoreResponse
    {
        return $this->core->post('/mod/bans', ['kind' => 'user', 'subject' => Ids::uuid($userId), 'reason' => self::reason($reason), 'expires_at' => null], $actor);
    }

    public function liftUserBans(Actor $actor, string $userId, string $reason): CoreResponse
    {
        return $this->core->post('/mod/bans/lift-subject', ['kind' => 'user', 'subject' => Ids::uuid($userId), 'reason' => self::reason($reason)], $actor);
    }

    public function liftBan(Actor $actor, string $id, string $reason): CoreResponse
    {
        return $this->core->post('/mod/bans/'.Ids::uuid($id).'/lift', ['reason' => self::reason($reason)], $actor);
    }

    /**
     * @param  'dead'|'queued'|'running'  $state
     * @return Page<Job>
     */
    public function jobs(Actor $actor, string $state, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ['state' => $state];

        return Page::fromArray($this->read($this->core->get('/mod/jobs', $query, $actor)), Job::listFrom(...));
    }

    public function retryJob(Actor $actor, int $id): CoreResponse
    {
        if ($id < 1) {
            throw CoreFailure::notFound();
        }

        return $this->core->post('/mod/jobs/'.$id.'/retry', [], $actor);
    }

    /** @return array{items: list<CoreAuditEntry>, next_before: int|null} */
    public function audit(Actor $actor, ?int $before): array
    {
        $query = ['limit' => self::PAGE_SIZE] + ($before === null ? [] : ['before' => $before]);
        $data = $this->read($this->core->get('/mod/audit', $query, $actor));
        $next = $data['next_before'] ?? null;

        return [
            'items' => CoreAuditEntry::listFrom(Json::list($data, 'items')),
            'next_before' => $next === null ? null : Json::int($data, 'next_before', 1),
        ];
    }

    /** @return array{ok: bool, checked: int, first_bad_seq: int|null} */
    public function verifyAudit(Actor $actor): array
    {
        $data = $this->read($this->core->post('/mod/audit/verify', [], $actor));
        $bad = $data['first_bad_seq'] ?? null;

        return [
            'ok' => Json::bool($data, 'ok'),
            'checked' => Json::int($data, 'checked'),
            'first_bad_seq' => $bad === null ? null : Json::int($data, 'first_bad_seq', 1),
        ];
    }

    /** @return Page<Appeal> */
    public function appeals(Actor $actor, string $status, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ['status' => $status];

        return Page::fromArray($this->read($this->core->get('/mod/appeals', $query, $actor)), static fn (array $items): array => Appeal::listFrom($items, true));
    }

    public function appeal(Actor $actor, string $id): AppealDetail
    {
        return AppealDetail::fromArray($this->read($this->core->get('/mod/appeals/'.Ids::uuid($id), [], $actor)));
    }

    public function decideAppeal(Actor $actor, string $id, string $decision, string $note): CoreResponse
    {
        if (! in_array($decision, self::APPEAL_DECISIONS, true)) {
            throw new InvalidArgumentException('Unknown appeal decision.');
        }

        return $this->core->post('/mod/appeals/'.Ids::uuid($id).'/decide', ['decision' => $decision, 'note' => self::note($note)], $actor);
    }

    /**
     * @param  'paste'|'user'|'collection'  $type
     * @return Page<Note>
     */
    public function notes(Actor $actor, string $type, string $id, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ['target_type' => $type, 'target_id' => $id];

        return Page::fromArray($this->read($this->core->get('/mod/notes', $query, $actor)), Note::listFrom(...));
    }

    /** @param 'paste'|'user'|'collection' $type */
    public function addNote(Actor $actor, string $type, string $id, string $body): CoreResponse
    {
        return $this->core->post('/mod/notes', ['target_type' => $type, 'target_id' => $id, 'body' => $body], $actor);
    }

    public function deleteNote(Actor $actor, string $id, string $reason): CoreResponse
    {
        return $this->core->post('/mod/notes/'.Ids::uuid($id).'/delete', ['reason' => self::reason($reason)], $actor);
    }

    /** @param list<string> $targets */
    public function bulk(Actor $actor, string $action, array $targets, ?string $reason, ?string $note, bool $dryRun): CoreResponse
    {
        return $this->core->post('/mod/bulk', [
            'action' => $action,
            'targets' => $targets,
            'reason' => $reason,
            'note' => $note,
            'dry_run' => $dryRun,
        ], $actor);
    }

    public function removeRevision(Actor $actor, string $id, int $revision, string $reason): CoreResponse
    {
        if ($revision < 1 || $revision > PasteMeta::MAX_REVISION) {
            throw CoreFailure::notFound();
        }

        return $this->core->post('/mod/pastes/'.Ids::paste($id).'/revisions/'.$revision.'/remove', ['reason' => self::reason($reason)], $actor);
    }

    /**
     * @param  'active'|'hidden'|null  $status
     * @return Page<Collection>
     */
    public function collections(Actor $actor, ?string $status, ?string $after): Page
    {
        $query = $this->pageQuery($after) + ($status === null ? [] : ['status' => $status]);

        return Page::fromArray($this->read($this->core->get('/mod/collections', $query, $actor)), Collection::listFrom(...));
    }

    public function collection(Actor $actor, string $id, int $page): CollectionDetail
    {
        if ($page < 1 || $page > self::MAX_COLLECTION_PAGE) {
            throw CoreFailure::notFound();
        }

        return CollectionDetail::fromArray($this->read($this->core->get('/mod/collections/'.Ids::paste($id), ['page' => $page], $actor)), $page);
    }

    /** @param 'hide'|'restore'|'remove' $action */
    public function collectionAction(Actor $actor, string $id, string $action, string $reason): CoreResponse
    {
        if (! in_array($action, self::COLLECTION_ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown collection moderation.');
        }

        return $this->core->post('/mod/collections/'.Ids::paste($id).'/'.$action, ['reason' => self::reason($reason)], $actor);
    }

    public function suppressChannel(Actor $actor, string $pasteId, string $reason, bool $suppress): CoreResponse
    {
        return $this->core->post('/mod/channel/pastes/'.Ids::paste($pasteId).($suppress ? '/suppress' : '/unsuppress'), ['reason' => self::reason($reason)], $actor);
    }

    public function channelRestriction(Actor $actor, string $userId): ?Restriction
    {
        $data = $this->read($this->core->get('/mod/channel/users/'.Ids::uuid($userId), [], $actor));
        if (! array_key_exists('restriction', $data)) {
            throw CoreUnavailable::malformed('restriction');
        }

        return $data['restriction'] === null ? null : Restriction::fromArray(Json::object($data, 'restriction'));
    }

    public function restrictChannel(Actor $actor, string $userId, string $reason, ?string $expiresAt): CoreResponse
    {
        return $this->core->post('/mod/channel/restrictions', ['user_id' => Ids::uuid($userId), 'reason' => self::reason($reason), 'expires_at' => $expiresAt], $actor);
    }

    public function liftChannelRestriction(Actor $actor, string $restrictionId, string $reason): CoreResponse
    {
        return $this->core->post('/mod/channel/restrictions/'.Ids::uuid($restrictionId).'/lift', ['reason' => self::reason($reason)], $actor);
    }

    /** @return array<string, mixed> */
    private function read(CoreResponse $response): array
    {
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return $response->json;
    }

    /** @return array<string, string|int> */
    private function pageQuery(?string $after): array
    {
        return Ids::page($after, self::PAGE_SIZE);
    }

    public static function reason(string $reason): string
    {
        $length = mb_strlen($reason);
        if ($length < 1 || $length > self::REASON_MAX || ! mb_check_encoding($reason, 'UTF-8') || preg_match('/[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/', $reason) === 1) {
            throw new InvalidArgumentException('A moderation reason has 1 to 500 characters.');
        }

        return $reason;
    }

    public static function note(string $note): string
    {
        if (mb_strlen($note) > self::NOTE_MAX || ! mb_check_encoding($note, 'UTF-8') || preg_match('/[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/', $note) === 1) {
            throw new InvalidArgumentException('A moderation note has at most 2000 characters.');
        }

        return $note;
    }

    /** @param array<string, mixed> $data */
    private function optionalPaste(array $data): ?PasteMeta
    {
        $paste = $data['paste'] ?? null;

        return $paste === null ? null : PasteMeta::fromArray(Json::asObject($paste, 'paste'));
    }
}
