<?php

declare(strict_types=1);

namespace Tests\Feature\Community;

use App\Core\Data\Person;
use App\Core\Data\SocialCodes;
use App\Core\GroupsApi;
use App\Seal\Tags;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\RateLimiter;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class SocialTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const PASTE = 'Ab3dE5gH9jK1';

    private const COMMENT = '0199a2b4-0000-7000-8000-00000000c001';

    public function test_guests_are_sent_to_sign_in_for_every_social_action(): void
    {
        $this->makeUser('bob_02');
        foreach (['/p/'.self::PASTE.'/react', '/comments/'.self::COMMENT.'/react', '/u/bob_02/follow', '/u/bob_02/unfollow', '/u/bob_02/block', '/u/bob_02/unblock'] as $path) {
            $this->post($path, ['reaction' => 'plus', 'on' => '1'])->assertRedirect('/login');
        }
        $this->get('/u/bob_02/followers')->assertRedirect('/login/back/u/bob_02/followers');
        $this->get('/following')->assertRedirect('/login/back/following');
        $this->assertSame([], $this->serviceRequests('core', 'POST /pastes/'.self::PASTE.'/reactions'));
    }

    public function test_a_paste_reaction_is_forwarded_and_answered_as_json(): void
    {
        $this->signIn($this->makeUser());
        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['counts' => ['plus' => 3, 'heart' => 0], 'mine' => ['plus']]));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])
            ->assertOk()->assertExactJson(['counts' => ['plus' => 3], 'mine' => ['plus']]);
        [$request] = $this->serviceRequests('core', 'POST /pastes/'.self::PASTE.'/reactions');
        $this->assertSame(['reaction' => 'plus', 'on' => true], $request->data());

        $this->post('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])->assertStatus(303)->assertRedirect('/p/'.self::PASTE.'#reactions');
    }

    public function test_invalid_reactions_never_reach_core(): void
    {
        $this->signIn($this->makeUser());
        foreach ([['reaction' => 'thumbsup', 'on' => '1'], ['reaction' => 'plus', 'on' => 'yes'], ['on' => '1']] as $fields) {
            $this->postJson('/p/'.self::PASTE.'/react', $fields)->assertStatus(422)->assertJsonPath('error.code', 'invalid');
        }
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => ['plus'], 'on' => '1'])->assertStatus(400);
        $this->post('/p/'.self::PASTE.'/react', ['reaction' => 'nope', 'on' => '1'])->assertRedirect('/p/'.self::PASTE.'#reactions')->assertSessionHas('notice.type', 'error');
        $this->postJson('/p/not-an-id/react', ['reaction' => 'plus', 'on' => '1'])->assertNotFound();
        $this->assertSame([], $this->serviceRequests('core', 'POST /pastes/'.self::PASTE.'/reactions'));
    }

    public function test_reaction_refusals_are_passed_on_and_a_lying_answer_is_refused(): void
    {
        $this->signIn($this->makeUser());
        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['error' => ['code' => 'forbidden', 'message' => 'x', 'reason' => 'rank_required']], 403));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'starry', 'on' => '1'])
            ->assertStatus(403)->assertExactJson(['error' => ['code' => 'forbidden', 'reason' => 'rank_required', 'message' => $this->t('common.errors.codes.rank_required')]]);
        $this->post('/p/'.self::PASTE.'/react', ['reaction' => 'starry', 'on' => '1'])
            ->assertRedirect('/p/'.self::PASTE.'#reactions')->assertSessionHas('notice', ['type' => 'error', 'text' => $this->t('common.errors.codes.rank_required')]);

        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['error' => ['code' => 'rate_limited', 'message' => 'x', 'retry_after' => 9]], 429));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])->assertStatus(429)->assertHeader('Retry-After', '9');

        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['counts' => ['plus' => 1], 'mine' => []]));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])->assertStatus(503);

        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['counts' => ['plus' => 0], 'mine' => ['plus']]));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])->assertStatus(503);

        $this->coreService('POST /pastes/'.self::PASTE.'/reactions', Http::response(['counts' => ['plus' => 1, 'evil' => 1], 'mine' => ['plus']]));
        $this->postJson('/p/'.self::PASTE.'/react', ['reaction' => 'plus', 'on' => '1'])->assertStatus(503);
    }

    public function test_a_comment_reaction_needs_its_paste_and_lands_on_the_comment(): void
    {
        $this->signIn($this->makeUser());
        $this->post('/comments/'.self::COMMENT.'/react', ['reaction' => 'lol', 'on' => '1'])->assertNotFound();
        $this->post('/comments/'.self::COMMENT.'/react', ['reaction' => 'lol', 'on' => '1', 'paste_id' => '../x'])->assertNotFound();
        $this->post('/comments/not-a-uuid/react', ['reaction' => 'lol', 'on' => '1', 'paste_id' => self::PASTE])->assertNotFound();

        $this->coreService('POST /comments/'.self::COMMENT.'/reactions', Http::response(['counts' => [], 'mine' => []]));
        $this->post('/comments/'.self::COMMENT.'/react', ['reaction' => 'lol', 'on' => '0', 'paste_id' => self::PASTE])
            ->assertStatus(303)->assertRedirect('/p/'.self::PASTE.'#c-'.self::COMMENT);
        [$request] = $this->serviceRequests('core', 'POST /comments/'.self::COMMENT.'/reactions');
        $this->assertSame(['reaction' => 'lol', 'on' => false], $request->data());
    }

    public function test_following_answers_json_and_refuses_yourself(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $this->signIn($alice);
        $this->coreService('POST /users/'.$bob->id.'/follow', Http::response(['following' => true, 'followers' => 12]));
        $this->postJson('/u/bob_02/follow')->assertOk()->assertExactJson(['following' => true, 'followers' => 12]);
        [$request] = $this->serviceRequests('core', 'POST /users/'.$bob->id.'/follow');
        $this->assertSame(['on' => true], $request->data());

        $this->postJson('/u/alice_01/follow')->assertStatus(422)->assertJsonPath('error.code', 'self')->assertJsonPath('error.message', $this->t('validation.codes.self'));
        $this->post('/u/alice_01/follow')->assertRedirect('/u/alice_01')->assertSessionHas('notice.type', 'error');
        $this->postJson('/u/nobody_here/follow')->assertNotFound();
        $this->assertCount(1, $this->serviceRequests('core', 'POST /users/'.$bob->id.'/follow'));

        $this->post('/u/bob_02/follow')->assertRedirect('/u/bob_02')->assertSessionHas('notice', ['type' => 'ok', 'text' => $this->t('public.profile.followed', ['name' => 'bob_02'])]);

        $this->coreService('POST /users/'.$bob->id.'/follow', Http::response(['following' => true, 'followers' => 12]));
        $this->postJson('/u/bob_02/unfollow')->assertStatus(503);

        $this->coreService('POST /users/'.$bob->id.'/follow', Http::response(['error' => ['code' => 'blocked', 'message' => 'x']], 403));
        $this->postJson('/u/bob_02/follow')->assertStatus(403)->assertJsonPath('error.code', 'blocked');
    }

    public function test_blocking_needs_a_confirmation_and_can_return_to_the_blocked_list(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $this->signIn($alice);
        $this->post('/u/bob_02/block')->assertRedirect('/u/bob_02')->assertSessionHas('notice', ['type' => 'error', 'text' => $this->t('validation.codes.confirm_required')]);
        $this->post('/u/alice_01/block', ['confirm' => '1'])->assertRedirect('/u/alice_01')->assertSessionHas('notice.type', 'error');
        $this->assertSame([], $this->serviceRequests('core', 'POST /users/'.$bob->id.'/block'));

        $this->coreService('POST /users/'.$bob->id.'/block', Http::response(['blocked' => true]));
        $this->post('/u/bob_02/block', ['confirm' => '1'])->assertRedirect('/u/bob_02')->assertSessionHas('notice.type', 'ok');
        [$request] = $this->serviceRequests('core', 'POST /users/'.$bob->id.'/block');
        $this->assertSame(['on' => true], $request->data());

        $this->coreService('POST /users/'.$bob->id.'/block', Http::response(['blocked' => false]));
        $this->post('/u/bob_02/unblock', ['return' => 'blocked'])->assertRedirect('/account/blocked')->assertSessionHas('notice.type', 'ok');
        $this->post('/u/bob_02/block', ['confirm' => '1'])->assertStatus(503);
    }

    public function test_follower_lists_are_shown_only_to_their_owner(): void
    {
        $alice = $this->makeUser();
        $bob = $this->makeUser('bob_02');
        $this->signIn($alice);
        $this->get('/u/bob_02/followers')->assertNotFound();
        $this->get('/u/bob_02/following')->assertNotFound();
        $this->assertSame([], $this->serviceRequests('core', 'GET /users/'.$bob->id.'/followers'));

        $this->coreService('GET /users/'.$alice->id.'/followers', Http::response([
            'items' => [['user_id' => $bob->id, 'username' => 'bob_02', 'rank' => null, 'since' => '2026-11-01T10:00:00Z']],
            'next' => 'AbCdEfGhIjKlMnOpQr',
        ]));
        $response = $this->get('/u/alice_01/followers')->assertOk()->assertViewHas('list', 'followers')
            ->assertViewHas('next', 'http://127.0.0.1/u/alice_01/followers/after/AbCdEfGhIjKlMnOpQr');
        $items = $response->viewData('items');
        $this->assertIsArray($items);
        $this->assertInstanceOf(Person::class, $items[0]);
        $this->assertSame('bob_02', $items[0]->username);

        $this->coreService('GET /users/'.$alice->id.'/following', Http::response(['items' => [], 'next' => null]));
        $this->get('/u/alice_01/following/after/AbCdEfGhIjKlMnOpQr')->assertOk()->assertViewHas('list', 'following')->assertViewHas('next', null);
        [$request] = $this->serviceRequests('core', 'GET /users/'.$alice->id.'/following');
        $this->assertStringContainsString('after=AbCdEfGhIjKlMnOpQr', $request->url());
    }

    public function test_the_following_feed_lists_followed_authors_and_counts_them(): void
    {
        $alice = $this->makeUser();
        $this->signIn($alice);
        $this->coreService('GET /discover/following', Http::response(['items' => [], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $this->coreService('GET /users/'.$alice->id.'/following', Http::response([
            'items' => [['user_id' => '0199a2b4-0000-7000-8000-0000000000b0', 'username' => 'bob_02', 'rank' => null, 'since' => '2026-11-01T10:00:00Z']],
            'next' => null,
        ]));
        $this->get('/following')->assertOk()->assertViewHas('pastes', [])->assertViewHas('followingCount', 1)
            ->assertViewHas('next', 'http://127.0.0.1/following/after/AbCdEfGhIjKlMnOpQr');

        $this->coreService('GET /users/'.$alice->id.'/profile', Http::response(['user_id' => $alice->id, 'rank' => null, 'bio' => null, 'pins' => [],
            'stats' => ['pastes' => 3, 'views' => 10, 'reactions' => 2, 'followers' => 4, 'following' => 7, 'per_month' => array_fill(0, 12, 0), 'top' => []]]));
        $this->get('/following/after/AbCdEfGhIjKlMnOpQr')->assertOk()->assertViewHas('followingCount', 7);
        $this->assertCount(1, $this->serviceRequests('core', 'GET /users/'.$alice->id.'/following'));
    }

    public function test_the_inbox_marks_the_first_page_read_through_its_newest_item(): void
    {
        $this->signIn($this->makeUser());
        $items = [self::notification('0199a2b4-0000-7000-8000-0000000000a2', false), self::notification('0199a2b4-0000-7000-8000-0000000000a1', true)];
        $this->coreService('GET /notifications', Http::response(['items' => $items, 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $this->coreService('POST /notifications/read', Http::response(['unread' => 0]));
        $response = $this->get('/inbox')->assertOk()->assertViewHas('unreadAtLoad', ['0199a2b4-0000-7000-8000-0000000000a2'])
            ->assertViewHas('next', 'http://127.0.0.1/inbox/after/AbCdEfGhIjKlMnOpQr');
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
        [$read] = $this->serviceRequests('core', 'POST /notifications/read');
        $this->assertSame(['through' => '0199a2b4-0000-7000-8000-0000000000a2'], $read->data());

        $this->get('/inbox/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $this->assertCount(1, $this->serviceRequests('core', 'POST /notifications/read'));

        $this->coreService('GET /notifications', Http::response(['items' => [self::notification('0199a2b4-0000-7000-8000-0000000000a1', true)], 'next' => null]));
        $this->get('/inbox')->assertOk()->assertViewHas('unreadAtLoad', []);
        $this->assertCount(1, $this->serviceRequests('core', 'POST /notifications/read'));
    }

    public function test_marking_read_validates_its_input(): void
    {
        $this->signIn($this->makeUser());
        $this->post('/inbox/read', ['through' => 'nope'])->assertRedirect('/inbox');
        $this->post('/inbox/read')->assertRedirect('/inbox');
        $this->assertSame([], $this->serviceRequests('core', 'POST /notifications/read'));

        $this->coreService('POST /notifications/read', Http::response(['unread' => 0]));
        $this->post('/inbox/read', ['all' => '1'])->assertRedirect('/inbox');
        $this->post('/inbox/read', ['through' => '0199a2b4-0000-7000-8000-0000000000a2'])->assertRedirect('/inbox');
        $requests = $this->serviceRequests('core', 'POST /notifications/read');
        $this->assertSame(['all' => true], $requests[0]->data());
        $this->assertSame(['through' => '0199a2b4-0000-7000-8000-0000000000a2'], $requests[1]->data());

        $this->coreService('POST /notifications/read', Http::response(['error' => ['code' => 'invalid', 'message' => 'x']], 422));
        $this->post('/inbox/read', ['all' => '1'])->assertRedirect('/inbox')->assertSessionHas('notice.type', 'error');
    }

    public function test_the_unread_count_is_json_and_rate_limited_per_account(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->coreService('GET /me/counts', Http::response(['notifications' => 4, 'messages' => 2, 'groups' => 3, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->getJson('/inbox/count')->assertOk()->assertExactJson(['unread' => 4, 'messages' => 2, 'groups' => 3, 'friend_requests' => 0, 'crew_requests' => 0])->assertHeader('Cache-Control', 'no-store, private');
        $this->coreService('GET /me/counts', Http::response(['notifications' => 4, 'messages' => 2, 'groups' => GroupsApi::MAX_UNREAD + 1, 'friend_requests' => 5000, 'crew_requests' => 0, 'later' => 1]));
        $this->getJson('/inbox/count')->assertOk()->assertJsonPath('groups', GroupsApi::MAX_UNREAD)->assertJsonPath('friend_requests', 999);
        $this->coreService('GET /me/counts', Http::response(['notifications' => 4, 'groups' => 3, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->getJson('/inbox/count')->assertStatus(503);
        $this->coreService('GET /me/counts', Http::response(['notifications' => 4, 'messages' => 2, 'groups' => 3, 'friend_requests' => 0, 'crew_requests' => 0]));
        for ($i = 3; $i < 120; $i++) {
            $this->getJson('/inbox/count')->assertOk();
        }
        $this->getJson('/inbox/count')->assertStatus(429)->assertJsonPath('error.code', 'rate_limited')->assertHeader('Retry-After');
        $this->assertCount(120, $this->serviceRequests('core', 'GET /me/counts'));
        $this->assertSame(0, RateLimiter::attempts('inbox-count:'.$user->id));
        $this->assertSame(121, RateLimiter::attempts('inbox-count:'.app(Tags::class)->throttleKey('inbox_count', $user->id)));
    }

    public function test_pages_reuse_the_unread_count_for_thirty_seconds_and_reading_refreshes_it(): void
    {
        $this->signIn($this->makeUser());
        $count = fn (): int => count($this->serviceRequests('core', 'GET /me/counts'));
        $badge = fn (): string => (string) $this->get('/keyboard')->assertOk()->getContent();
        $this->coreService('GET /me/counts', Http::response(['notifications' => 4, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->assertMatchesRegularExpression('#data-inbox-count[^>]*>4</span>#', $badge());
        $badge();
        $this->assertSame(1, $count());

        $this->travel(29)->seconds();
        $badge();
        $this->assertSame(1, $count());
        $this->travel(2)->seconds();
        $badge();
        $this->assertSame(2, $count());

        $this->coreService('POST /notifications/read', Http::response(['unread' => 0]));
        $this->coreService('GET /me/counts', Http::response(['notifications' => 0, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->post('/inbox/read', ['all' => '1'])->assertRedirect('/inbox');
        $this->assertDoesNotMatchRegularExpression('#data-inbox-count[^>]*>4</span>#', $badge());
        $this->assertSame(3, $count());

        $this->coreService('GET /me/counts', Http::response(['notifications' => 7, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->getJson('/inbox/count')->assertOk()->assertExactJson(['unread' => 7, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]);
        $this->assertMatchesRegularExpression('#data-inbox-count[^>]*>7</span>#', $badge());
        $this->assertSame(4, $count());
    }

    public function test_notification_settings_keep_telegram_choices_while_telegram_is_not_linked(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/account/notifications')->assertOk()->assertViewHas('types', SocialCodes::SWITCHABLE_TYPES);

        $this->post('/account/notifications', ['site' => ['comment', 'spam']])->assertRedirect('/account/notifications')->assertSessionHasErrors('site');
        $this->post('/account/notifications', ['site' => 'comment'])->assertSessionHasErrors('site');
        $this->post('/account/notifications', ['site' => ['x' => 'comment']])->assertSessionHasErrors('site');
        $this->assertSame([], $this->serviceRequests('core', 'POST /notifications/prefs'));

        $this->coreService('POST /notifications/prefs', Http::response(['site' => ['comment', 'reply'], 'telegram' => SocialCodes::TELEGRAM_DEFAULTS, 'telegram_linked' => false]));
        $this->post('/account/notifications', ['site' => ['reply', 'comment', 'reply'], 'telegram' => ['badge']])
            ->assertRedirect('/account/notifications')->assertSessionHas('notice.type', 'ok');
        [$request] = $this->serviceRequests('core', 'POST /notifications/prefs');
        $this->assertSame(['site' => ['comment', 'reply'], 'telegram' => SocialCodes::TELEGRAM_DEFAULTS], $request->data());

        $this->coreService('POST /notifications/prefs', Http::response(['site' => ['comment'], 'telegram' => [], 'telegram_linked' => false]));
        $this->post('/account/notifications', ['site' => ['reply', 'comment']])->assertStatus(503);
    }

    public function test_the_blocked_list_and_the_badges_page_render_for_the_owner(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/account/blocked')->assertOk();
        $this->get('/account/badges')->assertOk();
        $this->get('/account/security')->assertOk();
    }

    /** @return array<string, mixed> */
    private static function notification(string $id, bool $read): array
    {
        return [
            'id' => $id, 'type' => 'follow', 'created_at' => '2026-11-01T10:00:00Z', 'updated_at' => '2026-11-01T10:00:00Z', 'read' => $read, 'count' => 1,
            'actor' => ['user_id' => '0199a2b4-0000-7000-8000-0000000000b0', 'username' => 'bob_02', 'rank' => null],
            'paste' => null, 'comment_id' => null, 'codes' => null, 'threshold' => null, 'badge' => null, 'contest' => null, 'event' => null,
        ];
    }
}
