<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\FriendRelation;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Profile;
use App\Core\Data\Relation;
use App\Core\Data\UserStats;
use App\Core\Profiles;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Models\User;
use App\Support\SiteUrl;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class UserController extends Controller
{
    public const PER_PAGE = 50;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Profiles $profiles,
        private readonly SocialApi $social,
    ) {}

    public function show(Request $request, string $username, ?string $cursor = null): Response
    {
        $user = User::query()->where('username', $username)->first();
        if (! $user instanceof User) {
            throw CoreFailure::notFound();
        }
        $query = ['limit' => self::PER_PAGE];
        if ($cursor !== null) {
            $query['after'] = $cursor;
        }
        $actor = Actor::fromRequest($request);
        $response = $this->core->get('/users/'.$user->id.'/pastes', $query, $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, PasteMeta::listFrom(...));
        $profileResponse = $this->profiles->response($actor, $user->id);
        $profile = Profile::fromArray($profileResponse->json, $user->username);
        if ($profile->userId !== $user->id) {
            throw CoreUnavailable::malformed('user_id');
        }
        $extras = SocialApi::profileExtras($profileResponse, $user->id);
        $stats = $extras['stats'] ?? new UserStats(0, 0, 0, 0, array_fill(0, 12, 0), []);
        $isSelf = $actor->userId === $user->id;
        $paid = $profile->rank === 'rich' || $profile->rank === 'elite';
        $relation = $this->relation($actor, $user, $isSelf);

        return response()->view('user.show', [
            'member' => $user,
            'profile' => $profile,
            'page' => $page,
            'isFirst' => $cursor === null,
            'next' => $page->next !== null ? route('user.show.after', ['username' => $user->username, 'cursor' => $page->next]) : null,
            'stats' => $stats,
            'badges' => $extras['badges'],
            'banner' => $paid && ! $user->isBanned() ? $extras['banner'] : null,
            'relation' => $relation,
            'friend' => ($relation->friend ?? FriendRelation::none())->toArray(),
            'friendsCount' => $relation?->friend?->count,
            'isSelf' => $isSelf,
            'og' => $stats->pastes > 0 && ! $user->isBanned() ? [
                'title' => $user->username,
                'description' => Text::get('public.og.profile', ['count' => $stats->pastes, 'name' => $user->username]),
                'image' => SiteUrl::to('/og/u/'.$user->username.'.png'),
            ] : null,
        ]);
    }

    private function relation(Actor $actor, User $user, bool $isSelf): ?Relation
    {
        if (! $actor->isUser() || $isSelf) {
            return null;
        }
        try {
            return $this->social->relation($actor, $user->id);
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }
}
