<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\Bans;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\LoginLog;
use App\Auth\MoneyGate;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebCursor;
use App\Core\Admin\Moderation;
use App\Core\Admin\UserPastes;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Badge;
use App\Core\Data\Note;
use App\Core\Data\Restriction;
use App\Core\Data\SocialCodes;
use App\Core\Profiles;
use App\Core\Ranks;
use App\Core\SocialApi;
use App\Jobs\FreezePayments;
use App\Jobs\UnfreezePayments;
use App\Models\User;
use App\Pay\Data\PayAccount;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Social\Directory;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use App\Telegram\Data\TgLink;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\View\View;

final class UserController extends AdminController
{
    public const PAGE_SIZE = 50;

    public const ROLES = ['user', 'moderator', 'admin'];

    public const RANKS = ['none', 'rich', 'elite'];

    public const RESTRICTION_EXPIRIES = ['1d', '1w', '1M', 'never'];

    private const CURSOR_PURPOSE = 'users';

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly SessionRegistry $sessions,
        private readonly TwoFactor $twoFactor,
        private readonly LoginLog $logins,
        private readonly UserPastes $pastes,
        private readonly PasskeyStore $passkeys,
        private readonly Ranks $ranks,
        private readonly PayClient $pay,
        private readonly TgClient $telegram,
        private readonly MoneyGate $gate,
        private readonly Bans $bans,
        private readonly Directory $directory,
        private readonly SocialApi $social,
        private readonly Profiles $profiles,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $cursor = null): View
    {
        $query = User::query()->orderByDesc('created_at')->orderByDesc('id')->limit(self::PAGE_SIZE + 1);
        if ($cursor !== null) {
            $position = WebCursor::decode(self::CURSOR_PURPOSE, $cursor);
            if ($position === null) {
                abort(404);
            }
            $query->whereRaw(
                "(created_at, id) < (to_timestamp(0) + CAST(? AS bigint) * interval '1 microsecond', CAST(? AS uuid))",
                [$position[0], $position[1]],
            );
        }
        $users = $query->get()->all();
        $next = null;
        if (count($users) > self::PAGE_SIZE) {
            $users = array_slice($users, 0, self::PAGE_SIZE);
            $last = $users[self::PAGE_SIZE - 1];
            $next = route('admin.users.after', [
                'cursor' => WebCursor::encode(self::CURSOR_PURPOSE, (int) $last->created_at->format('Uu'), $last->id),
            ]);
        }

        return $this->page('admin.users.index', ['users' => $users, 'next' => $next, 'query' => null, 'ranks' => $this->ranksOf($request, array_values($users))], $request);
    }

    public function search(Request $request): RedirectResponse
    {
        $query = mb_strtolower(trim(FormInput::string($request, 'q', 64) ?? ''));
        if (preg_match('/\A[a-z0-9_]{1,24}\z/', $query) !== 1) {
            return $this->fail('admin.users', [], Text::get('admin.users.search_invalid'));
        }
        $this->record($request, 'user.search', 'user', $query, ['query' => $query]);

        return redirect()->route('admin.users.results', ['query' => $query], 303);
    }

    public function results(Request $request, string $query): View
    {
        $users = User::query()
            ->whereRaw("username LIKE ? ESCAPE '\\'", [addcslashes($query, '\\%_').'%'])
            ->orderBy('username')
            ->limit(self::PAGE_SIZE)
            ->get()
            ->all();

        return $this->page('admin.users.index', ['users' => $users, 'next' => null, 'query' => $query, 'ranks' => $this->ranksOf($request, array_values($users))], $request);
    }

    public function show(Request $request, string $username): View
    {
        $user = $this->find($username);
        $bannedBy = $user->banned_by === null ? null : User::query()->find($user->banned_by);
        $admin = CurrentUser::of($request)->isAdmin();

        return $this->page('admin.users.show', [
            'subject' => $user,
            'banReason' => $this->bans->reasonOf($user),
            ...$this->socialFacts($request, $user),
            'bannedBy' => $bannedBy instanceof User ? $bannedBy->username : null,
            'twoFactor' => $this->twoFactor->state($user),
            'sessionCount' => $this->sessions->countActive($user),
            'logins' => $this->logins->summary($user->id),
            'pastes' => $this->pastes->page($this->actor($request), $user->id, null, 20)->items,
            'roles' => self::ROLES,
            'self' => CurrentUser::of($request)->id === $user->id,
            'notes' => $this->moderation->notes($this->actor($request), 'user', $user->id, null)->items,
            'passkeys' => $this->passkeys->count($user),
            'noteMax' => Note::BODY_MAX,
            'subjectRank' => $this->ranksOf($request, [$user])[$user->id] ?? null,
            'payAccount' => $admin ? $this->payAccount($request, $user) : null,
            'telegramLink' => $this->telegramLink($request, $user),
            'channelRestriction' => $this->restriction($request, $user),
            'ranks' => self::RANKS,
            'restrictionExpiries' => self::RESTRICTION_EXPIRIES,
        ], $request);
    }

    public function rank(Request $request, string $username): RedirectResponse
    {
        $user = $this->find($username);
        $rank = FormInput::choice($request, 'rank', self::RANKS);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($rank === null || $reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return redirect()->route('admin.users.show', ['username' => $username], 303)->withErrors($refused);
        }
        try {
            $this->pay->setRank($this->actor($request), $user->id, $rank, $reason);
        } catch (ServiceRefusal $refusal) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('validation.codes.'.($refusal->is('no_change') ? 'no_change' : 'invalid')));
        }
        $this->record($request, 'pay.rank.set', 'user', $user->id, ['username' => $user->username, 'rank' => $rank, 'reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.rank_set'));
    }

    public function unlinkTelegram(Request $request, string $username): RedirectResponse
    {
        $user = $this->find($username);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return redirect()->route('admin.users.show', ['username' => $username], 303)->withErrors($refused);
        }
        try {
            $this->telegram->unlink($this->actor($request), $user->id, $reason);
        } catch (ServiceRefusal) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('validation.codes.not_linked'));
        }
        $this->record($request, 'tg.link.remove', 'user', $user->id, ['username' => $user->username, 'reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.telegram_unlinked'));
    }

    public function restrictChannel(Request $request, string $username): RedirectResponse
    {
        $user = $this->find($username);
        $expires = FormInput::choice($request, 'expires', self::RESTRICTION_EXPIRIES);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($expires === null || $reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $now = CarbonImmutable::now('UTC');
        $until = match ($expires) {
            '1d' => $now->addDay(),
            '1w' => $now->addWeek(),
            '1M' => $now->addMonthNoOverflow(),
            'never' => null,
        };
        $response = $this->moderation->restrictChannel($this->actor($request), $user->id, $reason, $until?->format('Y-m-d\TH:i:s\Z'));
        if ($response->status === 409) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('validation.codes.duplicate'));
        }
        if ($response->status !== 201) {
            throw CoreFailure::from($response);
        }
        $this->record($request, 'channel.restrict', 'user', $user->id, ['username' => $user->username, 'expires' => $expires, 'reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.channel_restricted'));
    }

    public function unrestrictChannel(Request $request, string $username): RedirectResponse
    {
        $user = $this->find($username);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $actor = $this->actor($request);
        $restriction = $this->moderation->channelRestriction($actor, $user->id);
        if ($restriction === null || ! $restriction->isOpen()) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('validation.codes.not_found'));
        }
        $response = $this->moderation->liftChannelRestriction($actor, $restriction->id, $reason);
        if ($response->status === 404 || $response->status === 409) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('validation.codes.'.($response->status === 404 ? 'not_found' : 'invalid_transition')));
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $this->record($request, 'channel.unrestrict', 'user', $user->id, ['username' => $user->username, 'restriction' => $restriction->id, 'reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.channel_unrestricted'));
    }

    /**
     * @param  list<User>  $users
     * @return array<string, 'rich'|'elite'|null>
     */
    private function ranksOf(Request $request, array $users): array
    {
        if ($users === []) {
            return [];
        }
        try {
            return $this->ranks->lookup($this->actor($request), array_map(static fn (User $user): string => $user->id, $users));
        } catch (CoreUnavailable|CoreFailure) {
            return [];
        }
    }

    private function payAccount(Request $request, User $user): ?PayAccount
    {
        try {
            return $this->pay->adminAccount($this->actor($request), $user->id);
        } catch (PayUnavailable|CoreFailure) {
            return null;
        }
    }

    private function telegramLink(Request $request, User $user): ?TgLink
    {
        try {
            return $this->telegram->link($this->actor($request), $user->id);
        } catch (TgUnavailable|CoreFailure) {
            return null;
        }
    }

    private function restriction(Request $request, User $user): ?Restriction
    {
        try {
            $restriction = $this->moderation->channelRestriction($this->actor($request), $user->id);
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }

        return $restriction !== null && $restriction->isOpen() ? $restriction : null;
    }

    public function ban(Request $request, string $username): RedirectResponse
    {
        $admin = CurrentUser::of($request);
        $user = $this->find($username);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        if ($user->id === $admin->id) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.users.cannot_target_self'));
        }
        if ($user->isBanned()) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.users.already_banned'));
        }
        $response = $this->moderation->banUser($this->actor($request), $user->id, $reason);
        if ($response->status !== 201 && ! ($response->status === 409 && $response->errorCode() === 'duplicate')) {
            throw CoreFailure::from($response);
        }
        DB::transaction(function () use ($request, $user, $admin, $reason): void {
            $this->bans->ban($user->id, $admin->id, $reason);
            $this->sessions->revokeAll($user->id);
            $this->record($request, 'ban.add', 'user', $user->id, ['username' => $user->username, 'reason' => $reason]);
        });
        $this->directory->pushQuietly($user->id);
        FreezePayments::dispatch($user->id, $admin->id, $admin->username, $reason);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.banned'));
    }

    public function unban(Request $request, string $username): RedirectResponse
    {
        $admin = CurrentUser::of($request);
        $user = $this->find($username);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->moderation->liftUserBans($this->actor($request), $user->id, $reason);
        if ($response->status !== 200) {
            throw CoreFailure::from($response);
        }
        DB::transaction(function () use ($request, $user, $reason): void {
            $this->bans->unban($user->id);
            $this->record($request, 'ban.lift', 'user', $user->id, ['username' => $user->username, 'reason' => $reason]);
        });
        $this->directory->pushQuietly($user->id);
        UnfreezePayments::dispatch($user->id, $admin->id, $admin->username, $reason);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.unbanned'));
    }

    public function role(Request $request, string $username): RedirectResponse
    {
        $admin = CurrentUser::of($request);
        $user = $this->find($username);
        $role = FormInput::choice($request, 'role', self::ROLES);
        if ($role === null || ! FormInput::confirmed($request)) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.role_and_confirm'));
        }
        if ($user->id === $admin->id) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.users.cannot_target_self'));
        }
        if ($user->role === $role) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.users.role_unchanged'));
        }
        $previous = $user->role;
        DB::transaction(function () use ($request, $user, $role, $previous): void {
            User::query()->whereKey($user->id)->update(['role' => $role]);
            $this->sessions->revokeAll($user->id);
            $this->record($request, 'user.role', 'user', $user->id, ['username' => $user->username, 'from' => $previous, 'to' => $role]);
        });

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.role_changed'));
    }

    public function revokeBadge(Request $request, string $username, string $code): RedirectResponse
    {
        $user = $this->find($username);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null || ! in_array($code, SocialCodes::BADGES, true)) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->social->revokeBadge($this->actor($request), $user->id, $code, $reason);
        if ($response->status === 404) {
            return $this->fail('admin.users.show', ['username' => $username], Text::get('admin.users.badge_missing'));
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $this->record($request, 'badge.revoke', 'user', $user->id, ['username' => $user->username, 'badge' => $code, 'reason' => $reason]);

        return $this->done($request, 'admin.users.show', ['username' => $username], Text::get('admin.users.badge_revoked'));
    }

    /** @return array{badges: list<Badge>, social: array{followers: int, following: int}|null} */
    private function socialFacts(Request $request, User $user): array
    {
        try {
            $extras = SocialApi::profileExtras($this->profiles->response($this->actor($request), $user->id), $user->id);
        } catch (CoreUnavailable|CoreFailure) {
            return ['badges' => [], 'social' => null];
        }
        $stats = $extras['stats'];

        return [
            'badges' => $extras['badges'],
            'social' => $stats === null || $stats->following === null ? null : ['followers' => $stats->followers, 'following' => $stats->following],
        ];
    }

    private function find(string $username): User
    {
        $user = User::query()->where('username', $username)->first();
        if (! $user instanceof User) {
            abort(404);
        }

        return $user;
    }
}
