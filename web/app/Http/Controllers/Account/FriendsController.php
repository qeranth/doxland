<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\Data\Friend;
use App\Core\Data\FriendRelation;
use App\Core\Data\FriendSettings;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\FriendsApi;
use App\Core\Ids;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Refusals;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Throwable;

final class FriendsController extends Controller
{
    public const BACK = ['friends', 'friends.requests', 'friends.sent', 'user.show', 'inbox', 'account.friends', 'messages.show'];

    public const CONFIRMED = ['remove'];

    public function __construct(
        private readonly FriendsApi $friends,
        private readonly Metrics $metrics,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $page = $this->friends->friends($actor, $cursor);

        return $this->list($request, 'community.friends.index', $page, 'since_day', $cursor, 'friends.after', [
            'visibility' => $this->visibility($actor),
        ]);
    }

    public function requests(Request $request, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $page = $this->friends->requests($actor, $cursor);
        if ($cursor === null) {
            FriendsApi::rememberRequests($request->session(), $actor, count($page->items));
        }

        return $this->list($request, 'community.friends.requests', $page, 'created_day', $cursor, 'friends.requests.after');
    }

    public function sent(Request $request, ?string $cursor = null): Response
    {
        $page = $this->friends->sent(Actor::fromRequest($request), $cursor);

        return $this->list($request, 'community.friends.sent', $page, 'created_day', $cursor, 'friends.sent.after');
    }

    public function ofUser(Request $request, string $username, ?string $cursor = null): Response
    {
        $username = Ids::username($username);
        $page = $this->friends->ofUser(Actor::fromRequest($request), $username, $cursor) ?? throw CoreFailure::notFound();
        $response = response()->view('user.friends', [
            'username' => $username,
            'items' => self::items($page, 'since_day'),
            'next' => $page->next === null ? null : route('user.friends.after', ['username' => $username, 'cursor' => $page->next]),
            'isFirst' => $cursor === null,
        ]);
        $response->headers->set('X-Robots-Tag', 'noindex');

        return $response;
    }

    public function act(Request $request, string $username, string $action): RedirectResponse|JsonResponse
    {
        if (! in_array($action, FriendsApi::ACTIONS, true)) {
            throw CoreFailure::notFound();
        }
        $username = Ids::username($username);
        $json = $request->expectsJson();
        $actor = Actor::fromRequest($request);
        if ($username === $actor->username) {
            $this->count($action, 'self');

            return $json ? JsonErrors::code(403, 'friend_cannot_request') : $this->back($request, $username, Text::get('community.friends.cannot_request', ['name' => $username]));
        }
        if (in_array($action, self::CONFIRMED, true) && ! $json && $request->request->get('confirm') !== '1') {
            return $this->back($request, $username, null);
        }
        $response = $this->friends->act($actor, $username, $action);
        FriendsApi::forgetRequests($request->session());
        SocialApi::forgetUnread($request->session());
        if (! $response->ok()) {
            $this->count($action, 'refused');
            if ($json) {
                return Refusals::json($response);
            }
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->back($request, $username, self::refusal($response, $username));
        }
        $state = self::state($response);
        $this->count($action, 'done');
        if ($json) {
            return response()->json(['state' => $state], 200, ['Cache-Control' => 'no-store, private']);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return $this->back($request, $username, null);
    }

    public function settings(Request $request): Response
    {
        return response()->view('account.friends', [
            'settings' => $this->friends->settings(Actor::fromRequest($request))->toArray(),
            'choices' => ['requests' => FriendSettings::REQUESTS, 'list' => FriendSettings::LIST],
        ]);
    }

    public function save(Request $request): RedirectResponse
    {
        $requests = match ($request->request->get('requests')) {
            'everyone' => 'everyone',
            'following' => 'following',
            'nobody' => 'nobody',
            default => null,
        };
        $list = match ($request->request->get('list')) {
            'me' => 'me',
            'friends' => 'friends',
            'everyone' => 'everyone',
            default => null,
        };
        $adds = match ($request->request->get('group_adds')) {
            'on' => true,
            'off' => false,
            default => null,
        };
        if ($requests === null || $list === null || $adds === null) {
            $this->count('settings', 'invalid');
            $errors = array_filter([
                'requests' => $requests === null ? Text::code('invalid') : null,
                'list' => $list === null ? Text::code('invalid') : null,
                'group_adds' => $adds === null ? Text::code('invalid') : null,
            ]);

            return redirect()->route('account.friends', [], 303)->withErrors($errors);
        }
        $response = $this->friends->saveSettings(Actor::fromRequest($request), new FriendSettings($requests, $list, $adds));
        if (! $response->ok()) {
            $this->count('settings', 'refused');
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.friends', [], 303)->withErrors(['requests' => Refusals::message($response)]);
        }
        $this->count('settings', 'saved');
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.friends', [], 303);
    }

    /**
     * @param  Page<Friend>  $page
     * @return list<array<string, mixed>>
     */
    public static function items(Page $page, string $dayKey): array
    {
        return array_map(static fn (Friend $friend): array => ['user' => $friend->user, $dayKey => $friend->day], $page->items);
    }

    /**
     * @param  Page<Friend>  $page
     * @param  array<string, mixed>  $extra
     */
    private function list(Request $request, string $view, Page $page, string $dayKey, ?string $cursor, string $after, array $extra = []): Response
    {
        $extra['counts'] ??= ['requests' => $this->friends->pendingRequests($request->session(), Actor::fromRequest($request)) ?? 0];

        return response()->view($view, $extra + [
            'items' => self::items($page, $dayKey),
            'next' => $page->next === null ? null : route($after, ['cursor' => $page->next]),
            'isFirst' => $cursor === null,
        ]);
    }

    /** @return 'me'|'friends'|'everyone' */
    private function visibility(Actor $actor): string
    {
        try {
            return $this->friends->settings($actor)->list;
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'friend_settings', $exception);

            return FriendSettings::defaults()->list;
        }
    }

    private function back(Request $request, string $username, ?string $error): RedirectResponse
    {
        $back = $request->request->get('back');
        $route = is_string($back) && in_array($back, self::BACK, true) ? $back : 'friends';
        $redirect = match ($route) {
            'user.show', 'messages.show' => redirect()->route($route, ['username' => $username], 303),
            default => redirect()->route($route, [], 303),
        };
        if ($error !== null) {
            $request->session()->flash('notice', ['type' => 'error', 'text' => $error]);
        }

        return $redirect;
    }

    private static function refusal(CoreResponse $response, string $username): string
    {
        return $response->errorCode() === 'friend_cannot_request'
            ? Text::get('community.friends.cannot_request', ['name' => $username])
            : Refusals::message($response);
    }

    private static function state(CoreResponse $response): string
    {
        return Json::enum($response->json, 'state', FriendRelation::STATES);
    }

    private function count(string $action, string $result): void
    {
        $this->metrics->increment('doxland_web_friends_total', ['action' => $action, 'result' => $result]);
    }
}
