<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\CoreUnavailable;
use App\Core\Data\FriendRelation;
use App\Core\Data\Relation;
use App\Core\FriendsApi;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class FriendsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /** @return array<string, mixed> */
    private static function ref(string $username = 'bob_02'): array
    {
        return ['username' => $username, 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => null];
    }

    /** @return array<string, mixed> */
    private static function friend(string $username = 'bob_02', string $key = 'since_day'): array
    {
        return ['user' => self::ref($username), $key => '2026-11-01'];
    }

    private function lists(): void
    {
        $this->core('GET /friends', Http::response(['items' => [self::friend(), self::friend('carol_03')], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $this->core('GET /friends/requests', Http::response(['items' => [self::friend('dave_04', 'created_day')], 'next' => null]));
        $this->core('GET /friends/sent', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /friends/settings', Http::response(['requests' => 'everyone', 'list' => 'friends', 'group_adds' => true]));
    }

    public function test_friend_pages_need_an_account(): void
    {
        foreach (['/friends', '/friends/requests', '/friends/sent', '/account/friends'] as $path) {
            $this->get($path)->assertRedirect();
        }
        $this->post('/friends/bob_02/request')->assertRedirect('/login');
        $this->assertSame([], $this->coreRequests('POST /friends/bob_02/request'));
    }

    public function test_the_lists_read_core_strictly_and_page_with_clean_urls(): void
    {
        $this->signedIn();
        $this->lists();
        $page = $this->get('/friends')->assertOk()->assertViewIs('community.friends.index');
        $items = $this->viewArray($page, 'items');
        $this->assertCount(2, $items);
        $this->assertSame(['bob_02', 'carol_03'], self::usernames(array_column($items, 'user')));
        $this->assertSame('2026-11-01', self::dig($items, 0, 'since_day'));
        $this->assertSame('http://127.0.0.1/friends/after/AbCdEfGhIjKlMnOpQr', $page->viewData('next'));
        $this->assertSame('friends', $page->viewData('visibility'));
        $this->assertSame(['requests' => 1], $page->viewData('counts'));
        $this->assertSame('limit=50', parse_url($this->coreRequests('GET /friends')[0]->url(), PHP_URL_QUERY));

        $this->get('/friends/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $this->assertStringEndsWith('limit=50&after=AbCdEfGhIjKlMnOpQr', $this->coreRequests('GET /friends')[1]->url());
        $this->get('/friends/after/short')->assertNotFound();
        $this->get('/friends?after=AbCdEfGhIjKlMnOpQr')->assertStatus(301);

        $requests = $this->get('/friends/requests')->assertOk()->assertViewIs('community.friends.requests');
        $this->assertSame('2026-11-01', self::dig($requests->viewData('items'), 0, 'created_day'));
        $this->get('/friends/sent')->assertOk()->assertViewIs('community.friends.sent')->assertViewHas('items', []);

        foreach ([
            ['items' => [self::friend(), self::friend()], 'next' => null],
            ['items' => [['user' => self::ref(), 'since_day' => 'yesterday']], 'next' => null],
            ['items' => [self::friend() + ['extra' => 1]], 'next' => null],
            ['items' => array_fill(0, 51, self::friend()), 'next' => null],
            ['items' => [], 'next' => null, 'more' => true],
        ] as $broken) {
            $this->core('GET /friends', Http::response($broken));
            $this->get('/friends')->assertStatus(503);
        }
    }

    public function test_someone_elses_friends_show_only_when_core_allows_it(): void
    {
        $this->core('GET /users/bob_02/friends', Http::response(['items' => [self::friend('carol_03')], 'next' => null]));
        $response = $this->get('/u/bob_02/friends')->assertOk()->assertViewIs('user.friends')->assertHeader('X-Robots-Tag', 'noindex');
        $this->assertSame('bob_02', $response->viewData('username'));
        $this->core('GET /users/eve_05/friends', self::coreError(404, 'not_found'));
        $this->get('/u/eve_05/friends')->assertNotFound();
        $this->get('/u/BAD!/friends')->assertNotFound();
    }

    public function test_friend_actions_reach_core_once_and_come_back_where_they_started(): void
    {
        $this->signedIn();
        $this->core('POST /friends/bob_02/request', Http::response(['state' => 'sent']));
        $this->post('/friends/bob_02/request', ['back' => 'user.show'])->assertStatus(303)->assertRedirect('/u/bob_02')->assertSessionHas('notice.type', 'ok');
        $this->post('/friends/bob_02/request', ['back' => 'https://evil.example'])->assertRedirect('/friends');
        $this->post('/friends/bob_02/request', ['back' => 'inbox'])->assertRedirect('/inbox');
        $this->assertCount(3, $this->coreRequests('POST /friends/bob_02/request'));
        $this->assertSame('', $this->coreRequests('POST /friends/bob_02/request')[0]->body());

        $this->post('/friends/bob_02/remove')->assertRedirect('/friends');
        $this->assertSame([], $this->coreRequests('POST /friends/bob_02/remove'));
        $this->core('POST /friends/bob_02/remove', Http::response(['state' => 'none']));
        $this->post('/friends/bob_02/remove', ['confirm' => '1'])->assertRedirect('/friends');
        $this->assertCount(1, $this->coreRequests('POST /friends/bob_02/remove'));

        $this->post('/friends/bob_02/block')->assertNotFound();
        $this->post('/friends/alice_01/request')->assertRedirect('/friends')->assertSessionHas('notice.type', 'error');
        $this->assertSame([], $this->coreRequests('POST /friends/alice_01/request'));

        $this->core('POST /friends/bob_02/accept', Http::response(['state' => 'friends']));
        $this->postJson('/friends/bob_02/accept')->assertOk()->assertExactJson(['state' => 'friends'])->assertHeader('Cache-Control', 'no-store, private');
        $this->core('POST /friends/bob_02/accept', Http::response(['state' => 'pals']));
        $this->postJson('/friends/bob_02/accept')->assertStatus(503);
    }

    public function test_every_refusal_reads_as_one_friendly_answer(): void
    {
        $this->signedIn();
        $this->core('POST /friends/zed_09/request', self::coreError(403, 'friend_cannot_request'));
        $this->post('/friends/zed_09/request')->assertRedirect('/friends')
            ->assertSessionHas('notice', ['type' => 'error', 'text' => $this->lang('community.friends.cannot_request', ['name' => 'zed_09'])]);
        $this->postJson('/friends/zed_09/request')->assertForbidden()->assertJsonPath('error.code', 'friend_cannot_request');
        $this->core('POST /friends/zed_09/request', self::coreError(429, 'rate_limited', ['retry_after' => 30]));
        $this->post('/friends/zed_09/request')->assertSessionHas('notice.type', 'error');
        $this->postJson('/friends/zed_09/request')->assertStatus(429)->assertHeader('Retry-After', '30');
        $this->core('POST /friends/zed_09/request', self::coreError(500, 'boom'));
        $this->post('/friends/zed_09/request')->assertStatus(503);
        $this->assertSame(FriendRelation::STATES, ['none', 'sent', 'received', 'friends']);
    }

    public function test_friend_settings_save_closed_values_only(): void
    {
        $this->signedIn();
        $this->lists();
        $this->get('/account/friends')->assertOk()->assertViewIs('account.friends')
            ->assertViewHas('settings', ['requests' => 'everyone', 'list' => 'friends', 'group_adds' => true]);
        foreach ([
            ['requests' => 'all', 'list' => 'me', 'group_adds' => 'on'],
            ['requests' => 'everyone', 'list' => 'public', 'group_adds' => 'on'],
            ['requests' => 'everyone', 'list' => 'me', 'group_adds' => '1'],
            [],
        ] as $bad) {
            $this->post('/account/friends', $bad)->assertRedirect('/account/friends')->assertSessionHasErrors();
        }
        $this->post('/account/friends', ['requests' => ['everyone'], 'list' => 'me', 'group_adds' => 'on'])->assertStatus(400);
        $this->assertSame([], $this->coreRequests('PUT /friends/settings'));
        $this->core('PUT /friends/settings', Http::response(['requests' => 'nobody', 'list' => 'me', 'group_adds' => false]));
        $this->post('/account/friends', ['requests' => 'nobody', 'list' => 'me', 'group_adds' => 'off'])->assertRedirect('/account/friends')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['requests' => 'nobody', 'list' => 'me', 'group_adds' => false], $this->coreBody($this->coreRequests('PUT /friends/settings')[0]));
        $this->core('PUT /friends/settings', self::coreError(422, 'invalid'));
        $this->post('/account/friends', ['requests' => 'nobody', 'list' => 'me', 'group_adds' => 'off'])->assertSessionHasErrors('requests');
    }

    public function test_the_pending_count_is_kept_for_thirty_seconds_and_dropped_after_an_action(): void
    {
        $this->signedIn();
        $this->lists();
        $this->get('/friends/sent')->assertOk();
        $this->get('/friends/sent')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /friends/requests'));
        $this->travel(FriendsApi::REQUESTS_TTL + 1)->seconds();
        $this->get('/friends/sent')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /friends/requests'));
        $this->core('POST /friends/bob_02/cancel', Http::response(['state' => 'none']));
        $this->post('/friends/bob_02/cancel', ['back' => 'friends.sent'])->assertRedirect('/friends/sent');
        $this->get('/friends/sent')->assertOk();
        $this->assertCount(3, $this->coreRequests('GET /friends/requests'));
    }

    public function test_the_relation_carries_the_friend_state_strictly(): void
    {
        $relation = Relation::fromArray(['following' => false, 'blocked' => false, 'friend' => ['state' => 'received', 'can_request' => false, 'count' => 12]]);
        $this->assertSame(12, $relation->friend?->count);
        foreach ([
            ['following' => false, 'blocked' => true, 'friend' => ['state' => 'friends', 'can_request' => false]],
            ['following' => false, 'blocked' => false, 'friend' => ['state' => 'sent', 'can_request' => true]],
            ['following' => false, 'blocked' => false, 'friend' => ['state' => 'pals', 'can_request' => false]],
            ['following' => false, 'blocked' => false, 'friend' => ['state' => 'none', 'can_request' => false, 'count' => 1001]],
            ['following' => false, 'blocked' => false, 'friend' => ['state' => 'none', 'can_request' => false, 'extra' => 1]],
        ] as $broken) {
            try {
                Relation::fromArray($broken);
                $this->fail('a malformed relation was accepted');
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
