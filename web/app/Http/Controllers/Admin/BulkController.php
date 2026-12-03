<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\BulkResult;
use App\Core\Data\Json;
use App\Support\Metrics;
use App\Support\TextField;
use App\Support\ValkeyHealth;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Contracts\Session\Session;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class BulkController extends AdminController
{
    public const SESSION_KEY = 'doxland.bulk';

    public const MAX_PREVIEWS = 4;

    public const TTL = 600;

    public const TOKEN = '/\A[A-Za-z0-9_-]{43}\z/';

    private const PASTE_ACTIONS = ['paste.hide', 'paste.remove', 'paste.restore', 'paste.purge'];

    private const REASON_ACTIONS = ['paste.hide', 'paste.remove', 'paste.restore', 'paste.purge', 'comment.hide'];

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly Throttle $throttle,
        private readonly RedisFactory $redis,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function preview(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $back = self::backRoute($request);
        $action = FormInput::choice($request, 'action', BulkResult::ACTIONS);
        if ($action === null) {
            return $this->fail($back, [], Text::get('admin.bulk.errors.action'));
        }
        if ($action === 'paste.purge' && (! $user->isAdmin() || ! Authenticator::isReauthFresh($request))) {
            return $this->guardPurge($request, $user->isAdmin());
        }
        $targets = self::targets($request->request->all('targets'), $action);
        if ($targets === null) {
            return $this->fail($back, [], Text::get('admin.bulk.errors.targets', ['max' => BulkResult::MAX_TARGETS]));
        }
        [$reason, $note] = $this->texts($request, $action);
        if ($reason === false || $note === false) {
            return $this->fail($back, [], Text::get(in_array($action, self::REASON_ACTIONS, true) ? 'admin.bulk.errors.reason' : 'admin.errors.note_invalid'));
        }
        $blocked = $this->throttle->attempt(ThrottleRule::BulkPreview, $user->id);
        if ($blocked > 0) {
            $this->metrics->increment('doxland_web_bulk_total', ['step' => 'preview', 'result' => 'throttled']);

            return $this->fail($back, [], Text::get('admin.bulk.errors.throttled', ['minutes' => (int) ceil($blocked / 60)]));
        }
        $response = $this->moderation->bulk($this->actor($request), $action, $targets, $reason, $note, true);
        if ($response->status !== 200) {
            $this->metrics->increment('doxland_web_bulk_total', ['step' => 'preview', 'result' => 'refused']);

            return $this->refused($back, [], $response->status, $response->errorCode());
        }
        $result = BulkResult::fromArray($response->json, $action, true, $targets);
        $token = rtrim(strtr(base64_encode(random_bytes(32)), '+/', '-_'), '=');
        $this->store($request->session(), $token, [
            'action' => $action,
            'targets' => $targets,
            'reason' => $reason,
            'note' => $note,
            'bulk_id' => $result->bulkId,
            'preview' => $result->results,
            'results' => null,
            'applied' => null,
            'skipped' => null,
            'created_at' => CarbonImmutable::now()->getTimestamp(),
        ]);
        $this->record($request, 'bulk.preview', 'bulk', $result->bulkId, [
            'action' => $action,
            'bulk_id' => $result->bulkId,
            'targets' => count($targets),
            'applied' => $result->applied,
            'skipped' => $result->skipped,
        ]);
        $this->metrics->increment('doxland_web_bulk_total', ['step' => 'preview', 'result' => 'ok']);

        return redirect()->route('admin.bulk.show', ['token' => $token], 303);
    }

    public function show(Request $request, string $token): View
    {
        $entry = $this->entry($request->session(), $token);
        if ($entry === null) {
            abort(404);
        }

        return $this->page('admin.bulk.show', [
            'token' => $token,
            'action' => $entry['action'],
            'targets' => $entry['targets'],
            'reason' => $entry['reason'],
            'note' => $entry['note'],
            'bulkId' => $entry['bulk_id'],
            'preview' => $entry['preview'],
            'results' => $entry['results'],
            'applied' => $entry['applied'],
            'skipped' => $entry['skipped'],
            'expiresAt' => CarbonImmutable::createFromTimestampUTC($entry['created_at'] + self::TTL),
            'needsReauth' => $entry['action'] === 'paste.purge',
        ], $request);
    }

    public function apply(Request $request, string $token): RedirectResponse
    {
        $session = $request->session();
        $user = CurrentUser::of($request);
        $entry = $this->entry($session, $token);
        if ($entry === null) {
            abort(404);
        }
        if ($entry['results'] !== null) {
            return $this->fail('admin.bulk.show', ['token' => $token], Text::get('admin.bulk.errors.used'));
        }
        if (! FormInput::confirmed($request)) {
            return $this->fail('admin.bulk.show', ['token' => $token], Text::get('admin.bulk.errors.confirm'));
        }
        if ($entry['action'] === 'paste.purge' && (! $user->isAdmin() || ! Authenticator::isReauthFresh($request))) {
            return $this->guardPurge($request, $user->isAdmin());
        }
        if (! $this->claim($token)) {
            $this->metrics->increment('doxland_web_bulk_total', ['step' => 'apply', 'result' => 'replayed']);

            return $this->fail('admin.bulk.show', ['token' => $token], Text::get('admin.bulk.errors.used'));
        }
        $entry['results'] = [];
        $this->store($session, $token, $entry);
        $session->save();
        try {
            $response = $this->moderation->bulk($this->actor($request), $entry['action'], $entry['targets'], $entry['reason'], $entry['note'], false);
        } catch (CoreUnavailable $exception) {
            $this->metrics->increment('doxland_web_bulk_total', ['step' => 'apply', 'result' => 'unavailable']);

            throw $exception;
        }
        if ($response->status !== 200) {
            $this->metrics->increment('doxland_web_bulk_total', ['step' => 'apply', 'result' => 'refused']);

            return $this->refused('admin.bulk.show', ['token' => $token], $response->status, $response->errorCode());
        }
        $result = BulkResult::fromArray($response->json, $entry['action'], false, $entry['targets']);
        $entry['results'] = $result->results;
        $entry['applied'] = $result->applied;
        $entry['skipped'] = $result->skipped;
        $entry['bulk_id'] = $result->bulkId;
        $this->store($session, $token, $entry);
        $this->record($request, 'bulk.apply', 'bulk', $result->bulkId, [
            'action' => $entry['action'],
            'bulk_id' => $result->bulkId,
            'targets' => count($entry['targets']),
            'applied' => $result->applied,
            'skipped' => $result->skipped,
        ]);
        $this->metrics->increment('doxland_web_bulk_total', ['step' => 'apply', 'result' => 'ok']);

        return $this->done($request, 'admin.bulk.show', ['token' => $token], Text::get('admin.bulk.applied', ['applied' => $result->applied, 'skipped' => $result->skipped]));
    }

    /**
     * @param  array<array-key, mixed>  $raw
     * @return list<string>|null
     */
    public static function targets(array $raw, string $action): ?array
    {
        if ($raw === [] || count($raw) > BulkResult::MAX_TARGETS || ! array_is_list($raw)) {
            return null;
        }
        $pattern = in_array($action, self::PASTE_ACTIONS, true) ? Json::PASTE_ID : Json::UUID;
        $targets = [];
        foreach ($raw as $target) {
            if (! is_string($target) || preg_match($pattern, $target) !== 1 || in_array($target, $targets, true)) {
                return null;
            }
            $targets[] = $target;
        }

        return $targets;
    }

    /** @return array{0: string|null|false, 1: string|null|false} */
    private function texts(Request $request, string $action): array
    {
        if (in_array($action, self::REASON_ACTIONS, true)) {
            $reason = TextField::line($request->request->get('reason'), 1, 500);

            return [$reason->ok() ? (string) $reason->value : false, null];
        }
        $note = TextField::line($request->request->get('note'), 0, 500);

        return [null, $note->ok() ? (string) $note->value : false];
    }

    private function guardPurge(Request $request, bool $admin): RedirectResponse
    {
        if (! $admin) {
            abort(404);
        }
        $request->session()->put(Authenticator::INTENDED, route('admin.pastes', [], false));

        return redirect()->route('account.reauth', [], 303);
    }

    /** @param array<string, string> $parameters */
    private function refused(string $route, array $parameters, int $status, ?string $code): RedirectResponse
    {
        return match ($status) {
            403 => $this->fail($route, $parameters, Text::get('admin.bulk.errors.forbidden')),
            422 => $this->fail($route, $parameters, Text::get('admin.bulk.errors.targets', ['max' => BulkResult::MAX_TARGETS])),
            429 => $this->fail($route, $parameters, Text::get('admin.bulk.errors.rate_limited')),
            409 => $this->fail($route, $parameters, Text::forCode('admin.errors.conflict.', $code, 'admin.errors.conflict.other')),
            default => throw new CoreFailure($status >= 400 && $status < 500 ? $status : 500, $code, null, null),
        };
    }

    private static function backRoute(Request $request): string
    {
        return match (FormInput::choice($request, 'from', ['pastes', 'reports', 'flags'])) {
            'reports' => 'admin.reports',
            'flags' => 'admin.flags',
            default => 'admin.pastes',
        };
    }

    private function claim(string $token): bool
    {
        if (! $this->valkey->available()) {
            return false;
        }
        try {
            $set = $this->redis->connection()->command('set', ['bulk:'.hash('sha256', $token), 'used', 'EX', self::TTL * 2, 'NX']);
        } catch (\Throwable $exception) {
            $this->valkey->failed($exception);

            return false;
        }

        return $set !== null && $set !== false;
    }

    /**
     * @return array{action: string, targets: list<string>, reason: string|null, note: string|null, bulk_id: string, preview: list<array{target: string, outcome: string, code: string|null}>, results: list<array{target: string, outcome: string, code: string|null}>|null, applied: int|null, skipped: int|null, created_at: int}|null
     */
    private function entry(Session $session, string $token): ?array
    {
        if (preg_match(self::TOKEN, $token) !== 1) {
            return null;
        }
        $entries = self::entries($session);

        return $entries[hash('sha256', $token)] ?? null;
    }

    /**
     * @param  array{action: string, targets: list<string>, reason: string|null, note: string|null, bulk_id: string, preview: list<array{target: string, outcome: string, code: string|null}>, results: list<array{target: string, outcome: string, code: string|null}>|null, applied: int|null, skipped: int|null, created_at: int}  $entry
     */
    private function store(Session $session, string $token, array $entry): void
    {
        $entries = self::entries($session);
        $entries[hash('sha256', $token)] = $entry;
        if (count($entries) > self::MAX_PREVIEWS) {
            uasort($entries, static fn (array $a, array $b): int => $a['created_at'] <=> $b['created_at']);
            $entries = array_slice($entries, -self::MAX_PREVIEWS, null, true);
        }
        $session->put(self::SESSION_KEY, $entries);
    }

    /**
     * @return array<string, array{action: string, targets: list<string>, reason: string|null, note: string|null, bulk_id: string, preview: list<array{target: string, outcome: string, code: string|null}>, results: list<array{target: string, outcome: string, code: string|null}>|null, applied: int|null, skipped: int|null, created_at: int}>
     */
    private static function entries(Session $session): array
    {
        $stored = $session->get(self::SESSION_KEY);
        if (! is_array($stored)) {
            return [];
        }
        $now = CarbonImmutable::now()->getTimestamp();
        $entries = [];
        foreach ($stored as $hash => $entry) {
            if (! is_string($hash) || preg_match('/\A[0-9a-f]{64}\z/', $hash) !== 1 || ! is_array($entry)) {
                continue;
            }
            $parsed = self::parseEntry($entry, $now);
            if ($parsed !== null) {
                $entries[$hash] = $parsed;
            }
        }

        return array_slice($entries, -self::MAX_PREVIEWS, null, true);
    }

    /**
     * @param  array<array-key, mixed>  $entry
     * @return array{action: string, targets: list<string>, reason: string|null, note: string|null, bulk_id: string, preview: list<array{target: string, outcome: string, code: string|null}>, results: list<array{target: string, outcome: string, code: string|null}>|null, applied: int|null, skipped: int|null, created_at: int}|null
     */
    private static function parseEntry(array $entry, int $now): ?array
    {
        $action = $entry['action'] ?? null;
        $created = $entry['created_at'] ?? null;
        $bulkId = $entry['bulk_id'] ?? null;
        $reason = $entry['reason'] ?? null;
        $note = $entry['note'] ?? null;
        $applied = $entry['applied'] ?? null;
        $skipped = $entry['skipped'] ?? null;
        if (! is_string($action) || ! in_array($action, BulkResult::ACTIONS, true)
            || ! is_int($created) || $created > $now + 60 || $now - $created > self::TTL
            || ! is_string($bulkId) || preg_match(Json::UUID, $bulkId) !== 1
            || ($reason !== null && ! is_string($reason)) || ($note !== null && ! is_string($note))
            || ($applied !== null && ! is_int($applied)) || ($skipped !== null && ! is_int($skipped))) {
            return null;
        }
        $targets = self::targets(is_array($entry['targets'] ?? null) ? $entry['targets'] : [], $action);
        $preview = self::outcomes($entry['preview'] ?? null);
        $results = ($entry['results'] ?? null) === null ? null : self::outcomes($entry['results']);
        if ($targets === null || $preview === null || (($entry['results'] ?? null) !== null && $results === null)) {
            return null;
        }

        return [
            'action' => $action,
            'targets' => $targets,
            'reason' => $reason,
            'note' => $note,
            'bulk_id' => $bulkId,
            'preview' => $preview,
            'results' => $results,
            'applied' => $applied,
            'skipped' => $skipped,
            'created_at' => $created,
        ];
    }

    /** @return list<array{target: string, outcome: string, code: string|null}>|null */
    private static function outcomes(mixed $items): ?array
    {
        if (! is_array($items) || ! array_is_list($items) || count($items) > BulkResult::MAX_TARGETS) {
            return null;
        }
        $out = [];
        foreach ($items as $item) {
            $target = is_array($item) ? ($item['target'] ?? null) : null;
            $outcome = is_array($item) ? ($item['outcome'] ?? null) : null;
            $code = is_array($item) ? ($item['code'] ?? null) : null;
            if (! is_string($target) || ! is_string($outcome) || ! in_array($outcome, BulkResult::OUTCOMES, true)
                || ($code !== null && (! is_string($code) || ! in_array($code, BulkResult::CODES, true)))) {
                return null;
            }
            $out[] = ['target' => $target, 'outcome' => $outcome, 'code' => $code];
        }

        return $out;
    }
}
