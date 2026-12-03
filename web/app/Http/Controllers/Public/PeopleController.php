<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\SocialCodes;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Refusals;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class PeopleController extends Controller
{
    public function __construct(
        private readonly SocialApi $social,
        private readonly Metrics $metrics,
    ) {}

    public function follow(Request $request, string $username): RedirectResponse|JsonResponse
    {
        return $this->follows($request, $username, true);
    }

    public function unfollow(Request $request, string $username): RedirectResponse|JsonResponse
    {
        return $this->follows($request, $username, false);
    }

    public function block(Request $request, string $username): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            return $this->back($request, $username, 'error', Text::get('validation.codes.confirm_required'));
        }

        return $this->blocks($request, $username, true);
    }

    public function unblock(Request $request, string $username): RedirectResponse
    {
        return $this->blocks($request, $username, false);
    }

    public function followers(Request $request, string $username, ?string $cursor = null): Response
    {
        return $this->people($request, $username, 'followers', $cursor);
    }

    public function following(Request $request, string $username, ?string $cursor = null): Response
    {
        return $this->people($request, $username, 'following', $cursor);
    }

    private function follows(Request $request, string $username, bool $on): RedirectResponse|JsonResponse
    {
        $target = self::member($username);
        $me = CurrentUser::of($request);
        $json = $request->expectsJson();
        if ($target->id === $me->id) {
            return $json ? JsonErrors::code(422, 'self') : $this->back($request, $username, 'error', JsonErrors::message('self'));
        }
        $response = $this->social->follow(Actor::fromRequest($request), $target->id, $on);
        if ($response->ok()) {
            $following = Json::bool($response->json, 'following');
            $followers = Json::int($response->json, 'followers', 0, SocialCodes::MAX_COUNT);
            if ($following !== $on) {
                throw CoreUnavailable::malformed('following');
            }
            $this->metrics->increment('doxland_web_social_total', ['action' => $on ? 'follow' : 'unfollow', 'result' => 'ok']);
            if ($json) {
                return response()->json(['following' => $following, 'followers' => $followers]);
            }

            return $this->back($request, $username, 'ok', Text::get($on ? 'public.profile.followed' : 'public.profile.unfollowed', ['name' => $target->username]));
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => $on ? 'follow' : 'unfollow', 'result' => 'refused']);
        if ($json) {
            return Refusals::json($response);
        }
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->back($request, $username, 'error', Refusals::message($response));
    }

    private function blocks(Request $request, string $username, bool $on): RedirectResponse
    {
        $target = self::member($username);
        if ($target->id === CurrentUser::of($request)->id) {
            return $this->back($request, $username, 'error', Text::get('validation.codes.self'));
        }
        $response = $this->social->block(Actor::fromRequest($request), $target->id, $on);
        if ($response->ok()) {
            if (Json::bool($response->json, 'blocked') !== $on) {
                throw CoreUnavailable::malformed('blocked');
            }
            $this->metrics->increment('doxland_web_social_total', ['action' => $on ? 'block' : 'unblock', 'result' => 'ok']);
            $text = Text::get($on ? 'public.profile.blocked' : 'public.profile.unblocked', ['name' => $target->username]);
            if ($request->request->get('return') === 'blocked') {
                $request->session()->flash('notice', ['type' => 'ok', 'text' => $text]);

                return redirect()->route('account.blocked', [], 303);
            }

            return $this->back($request, $username, 'ok', $text);
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => $on ? 'block' : 'unblock', 'result' => 'refused']);
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->back($request, $username, 'error', Refusals::message($response));
    }

    private function people(Request $request, string $username, string $list, ?string $cursor): Response
    {
        $target = self::member($username);
        if ($target->id !== CurrentUser::of($request)->id) {
            throw CoreFailure::notFound();
        }
        $page = $this->social->people(Actor::fromRequest($request), $target->id, $list, $cursor);

        return response()->view('community.followers', [
            'items' => $page->items,
            'list' => $list,
            'next' => $page->next === null ? null : route('user.'.$list.'.after', ['username' => $target->username, 'cursor' => $page->next]),
        ]);
    }

    private function back(Request $request, string $username, string $type, string $text): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => $type, 'text' => $text]);

        return redirect()->route('user.show', ['username' => $username], 303);
    }

    public static function member(string $username): User
    {
        $user = User::query()->where('username', $username)->first();
        if (! $user instanceof User) {
            throw CoreFailure::notFound();
        }

        return $user;
    }
}
