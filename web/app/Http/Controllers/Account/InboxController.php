<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CountsApi;
use App\Core\CrewsApi;
use App\Core\Data\Json;
use App\Core\GroupsApi;
use App\Core\MessagesApi;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\RequireMessages;
use App\Http\Middleware\SecurityHeaders;
use App\Seal\Tags;
use App\Support\Http\JsonErrors;
use App\Support\Nav\Nav;
use App\View\JsonScript;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\RateLimiter;

final class InboxController extends Controller
{
    public const COUNT_PER_MINUTE = 120;

    public function __construct(
        private readonly SocialApi $social,
        private readonly MessagesApi $messages,
        private readonly GroupsApi $groups,
        private readonly Tags $tags,
        private readonly CountsApi $counts,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $page = $this->social->notifications($actor, $cursor);
        $unread = [];
        foreach ($page->items as $item) {
            if (! $item->read) {
                $unread[] = $item->id;
            }
        }
        $first = $page->items[0] ?? null;
        if ($cursor === null && $first !== null && $unread !== []) {
            $marked = $this->social->markRead($actor, $first->id);
            if (! $marked->ok() && $marked->status !== 422) {
                throw CoreFailure::from($marked);
            }
            SocialApi::forgetUnread($request->session());
        }
        $vaults = [];
        foreach ($page->items as $item) {
            $vault = $item->paste?->vault();
            if ($vault !== null) {
                $vaults[] = $vault;
            }
        }
        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');

        return response()->view('community.inbox', [
            'vaults' => $vaults === [] ? null : JsonScript::encode($vaults),
            'items' => $page->items,
            'unreadAtLoad' => $unread,
            'next' => $page->next === null ? null : route('inbox.after', ['cursor' => $page->next]),
            'messagesUnread' => $cursor === null ? $this->messages->recentUnread($request->session(), $actor) : null,
            'groupsUnread' => $cursor === null ? $this->groups->recentUnread($request->session(), $actor) : null,
        ]);
    }

    public function read(Request $request): RedirectResponse
    {
        $through = $request->request->get('through');
        $all = $request->request->get('all') === '1';
        if (! $all && (! is_string($through) || preg_match(Json::UUID, $through) !== 1)) {
            return redirect()->route('inbox', [], 303);
        }
        $response = $this->social->markRead(Actor::fromRequest($request), $all ? null : (string) $through);
        SocialApi::forgetUnread($request->session());
        if (! $response->ok()) {
            if ($response->status !== 422 && $response->status !== 429) {
                throw CoreFailure::from($response);
            }
            $request->session()->flash('notice', ['type' => 'error', 'text' => Text::code('invalid')]);
        }

        return redirect()->route('inbox', [], 303);
    }

    public function count(Request $request): JsonResponse
    {
        $key = 'inbox-count:'.$this->tags->throttleKey('inbox_count', CurrentUser::of($request)->id);
        if (RateLimiter::hit($key, 60) > self::COUNT_PER_MINUTE) {
            return JsonErrors::code(429, 'rate_limited', max(1, RateLimiter::availableIn($key)));
        }
        $actor = Actor::fromRequest($request);
        $session = $request->session();
        $before = SocialApi::rememberedUnread($session, $actor);
        $counts = $this->counts->fetch($session, $actor);
        if ($before !== $counts['notifications']) {
            CrewsApi::forgetTag($session);
        }
        $messages = RequireMessages::on();

        return response()->json([
            'unread' => $counts['notifications'],
            'messages' => $messages ? $counts['messages'] : null,
            'groups' => $messages ? $counts['groups'] : null,
            'friend_requests' => $counts['friend_requests'],
            'crew_requests' => $counts['crew_requests'],
        ], 200, ['Cache-Control' => 'no-store, private']);
    }
}
