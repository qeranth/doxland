<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\Data\ConversationWith;
use App\Core\Data\Json;
use App\Core\Ids;
use App\Core\MessagesApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\Refusals;
use App\Support\TextField;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Throwable;

final class MessagesController extends Controller
{
    public const ACTIONS = ['accept' => 'accept', 'decline' => 'decline', 'mute' => 'mute', 'unmute' => 'unmute', 'delete' => 'hide'];

    public const CONFIRMED = ['decline', 'delete'];

    public const REPORT_REASONS = ['harassment', 'spam', 'illegal', 'other'];

    public const REPORT_ITEMS = 10;

    public const NOTE_MAX = 500;

    public const MAX_REPORT_BYTES = 393_216;

    private const B64_32 = '/\A[A-Za-z0-9_-]{43}\z/';

    private const RECORD = '/\A[A-Za-z0-9_-]{16,29390}\z/';

    public function __construct(
        private readonly MessagesApi $messages,
        private readonly Metrics $metrics,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        return $this->list($request, $cursor, false);
    }

    public function requests(Request $request, ?string $cursor = null): Response
    {
        return $this->list($request, $cursor, true);
    }

    public function create(Request $request): Response
    {
        Nav::classify($request, 'protected');

        return response()->view('community.messages.new', ['username' => '']);
    }

    public function start(Request $request): Response|RedirectResponse
    {
        $raw = $request->request->get('username');
        $username = is_string($raw) ? mb_strtolower(trim($raw)) : '';
        $actor = Actor::fromRequest($request);
        if (preg_match(Json::USERNAME, $username) !== 1 || $username === $actor->username) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'start', 'result' => 'cannot']);

            return response()->view('community.messages.new', [
                'username' => is_string($raw) && mb_check_encoding($raw, 'UTF-8') ? mb_substr(trim($raw), 0, 24) : '',
                'error' => Text::get('community.messages.cannot'),
            ], 422);
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'start', 'result' => 'open']);

        return redirect()->route('messages.show', ['username' => $username], 303);
    }

    public function show(Request $request, string $username): Response
    {
        $actor = Actor::fromRequest($request);
        $username = Ids::username($username);
        Nav::classify($request, 'protected');
        $with = $username === $actor->username ? null : $this->messages->with($actor, $username);
        $state = self::state($with);
        if ($with === null || $state === 'cannot') {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'open', 'result' => 'cannot']);

            return response()->view('community.messages.show', [
                'state' => 'cannot',
                'username' => $username,
                'with' => null,
                'withId' => null,
                'me' => CurrentUser::of($request)->id,
                'conv' => null,
                'canSend' => false,
                'first' => null,
                'cryptoWorker' => false,
            ]);
        }
        SecurityHeaders::allowCryptoWorker($request);
        SecurityHeaders::allowBlobImages($request);
        if ($with->conv !== null && $with->conv['unread']) {
            MessagesApi::forgetUnread($request->session());
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'open', 'result' => $state]);

        return response()->view('community.messages.show', [
            'state' => $state,
            'username' => $username,
            'with' => $with->with,
            'withId' => $with->userId,
            'me' => CurrentUser::of($request)->id,
            'conv' => $with->conv === null ? null : ['id' => $with->conv['conv'], 'state' => $with->conv['state'], 'muted' => $with->conv['muted'], 'mine' => $with->conv['mine']],
            'canSend' => $with->canSend,
            'first' => $with->conv === null ? $with->first : null,
            'cryptoWorker' => true,
        ]);
    }

    /** @return 'ready'|'waiting'|'closed'|'request'|'cannot' */
    public static function state(?ConversationWith $with): string
    {
        if ($with === null || ($with->conv === null && ! $with->canSend)) {
            return 'cannot';
        }
        $conv = $with->conv;

        return match (true) {
            $conv !== null && ($conv['state'] === 'closed' || $conv['state'] === 'declined' || ! $with->canSend) => 'closed',
            $conv !== null && $conv['state'] === 'request' && $conv['mine'] => 'request',
            $with->state === 'waiting' => 'waiting',
            default => 'ready',
        };
    }

    public function act(Request $request, string $username, string $action): RedirectResponse|JsonResponse
    {
        $core = self::ACTIONS[$action] ?? throw CoreFailure::notFound();
        $json = $request->expectsJson();
        if (in_array($action, self::CONFIRMED, true) && ! $json && $request->request->get('confirm') !== '1') {
            return redirect()->route('messages.show', ['username' => Ids::username($username)], 303);
        }
        $actor = Actor::fromRequest($request);
        $with = $this->conversation($actor, $username);
        if ($with->conv === null || ($action === 'accept' && ($with->conv['state'] !== 'request' || $with->conv['mine']))) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => $action, 'result' => 'refused']);

            return $json ? JsonErrors::code(409, 'dm_not_allowed') : $this->back($request, $username, Text::get('community.messages.cannot'));
        }
        $response = $this->messages->act($actor, $with->conv['conv'], $core);
        MessagesApi::forgetUnread($request->session());
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => $action, 'result' => 'refused']);
            if ($json) {
                return JsonErrors::of($response);
            }
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->back($request, $username, Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => $action, 'result' => 'done']);
        if ($json) {
            return response()->json(['state' => $response->json['state'] ?? null], 200, ['Cache-Control' => 'no-store, private']);
        }

        return in_array($action, self::CONFIRMED, true)
            ? redirect()->route('messages', [], 303)
            : redirect()->route('messages.show', ['username' => $with->with->username], 303);
    }

    public function report(Request $request, string $username): Response
    {
        $with = $this->conversation(Actor::fromRequest($request), $username);
        if ($with->conv === null) {
            throw CoreFailure::notFound();
        }
        SecurityHeaders::allowCryptoWorker($request);
        SecurityHeaders::allowBlobImages($request);
        Nav::classify($request, 'protected');

        return response()->view('community.messages.report', [
            'with' => $with->with,
            'withId' => $with->userId,
            'me' => CurrentUser::of($request)->id,
            'conv' => ['id' => $with->conv['conv'], 'state' => $with->conv['state'], 'muted' => $with->conv['muted'], 'mine' => $with->conv['mine']],
            'reasons' => self::REPORT_REASONS,
            'cryptoWorker' => true,
        ]);
    }

    public function storeReport(Request $request, string $username): JsonResponse
    {
        $actor = Actor::fromRequest($request);
        $body = JsonBody::object($request, self::MAX_REPORT_BYTES, 4);
        $report = $body === null ? null : self::reportBody($body);
        if ($report === null) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'report', 'result' => 'invalid']);

            return JsonErrors::code(422, 'invalid');
        }
        $with = $this->conversation($actor, $username);
        if ($with->conv === null) {
            return JsonErrors::code(404, 'not_found');
        }
        $response = $this->messages->report($actor, ['conv' => $with->conv['conv']] + $report);
        if ($response->status !== 201 && $response->status !== 200) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'report', 'result' => 'refused']);

            return JsonErrors::of($response);
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'report', 'result' => 'filed']);

        return response()->json(['ok' => true], 201, ['Cache-Control' => 'no-store, private']);
    }

    /**
     * @param  array<string, mixed>  $body
     * @return array{reason: string, note: string, items: list<array<string, mixed>>}|null
     */
    public static function reportBody(array $body): ?array
    {
        if (! JsonBody::only($body, ['reason', 'note', 'items'])) {
            return null;
        }
        $reason = $body['reason'] ?? null;
        $note = TextField::block($body['note'] ?? '', 0, self::NOTE_MAX);
        $items = $body['items'] ?? null;
        if (! is_string($reason) || ! in_array($reason, self::REPORT_REASONS, true) || ! $note->ok() || ! is_array($items) || ! array_is_list($items)
            || $items === [] || count($items) > self::REPORT_ITEMS) {
            return null;
        }
        $clean = [];
        $seen = [];
        foreach ($items as $raw) {
            $item = is_array($raw) ? self::stringKeys($raw) : null;
            if ($item === null || ! JsonBody::only($item, ['seq', 'record', 'fk', 'c_f', 'rt', 'from_device', 'to_device', 'minute'])
                || count($item) !== 8) {
                return null;
            }
            $seq = $item['seq'] ?? null;
            $minute = $item['minute'] ?? null;
            if (! is_int($seq) || $seq < 1 || isset($seen[$seq]) || ! is_int($minute) || $minute < 0 || $minute > 4_294_967_295
                || ! self::matches($item['record'] ?? null, self::RECORD)
                || ! self::matches($item['fk'] ?? null, self::B64_32) || ! self::matches($item['c_f'] ?? null, self::B64_32) || ! self::matches($item['rt'] ?? null, self::B64_32)
                || ! self::matches($item['from_device'] ?? null, Json::UUID) || ! self::matches($item['to_device'] ?? null, Json::UUID)) {
                return null;
            }
            $seen[$seq] = true;
            $clean[] = $item;
        }

        return ['reason' => $reason, 'note' => (string) $note->value, 'items' => $clean];
    }

    private function list(Request $request, ?string $cursor, bool $requests): Response
    {
        $actor = Actor::fromRequest($request);
        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');
        $page = $this->messages->conversations($actor, $cursor, $requests);
        try {
            $counts = $this->messages->unread($actor);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'dm_counts', $exception);
            $counts = null;
        }
        $route = $requests ? 'messages.requests.after' : 'messages.after';

        return response()->view($requests ? 'community.messages.requests' : 'community.messages.index', [
            $requests ? 'requests' : 'conversations' => $page->items,
            'next' => $page->next === null ? null : route($route, ['cursor' => $page->next]),
            'counts' => $counts,
            'isFirst' => $cursor === null,
        ]);
    }

    private function conversation(Actor $actor, string $username): ConversationWith
    {
        return $this->openable($actor, Ids::username($username)) ?? throw CoreFailure::notFound();
    }

    private function openable(Actor $actor, string $username): ?ConversationWith
    {
        if ($username === $actor->username) {
            return null;
        }
        $with = $this->messages->with($actor, $username);

        return $with === null || ($with->conv === null && ! $with->canSend) ? null : $with;
    }

    private function back(Request $request, string $username, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'error', 'text' => $message]);

        return redirect()->route('messages.show', ['username' => Ids::username($username)], 303);
    }

    private static function matches(mixed $value, string $pattern): bool
    {
        return is_string($value) && preg_match($pattern, $value) === 1;
    }

    /**
     * @param  array<array-key, mixed>  $item
     * @return array<string, mixed>
     */
    private static function stringKeys(array $item): array
    {
        $out = [];
        foreach ($item as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }
}
