<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Actor;
use App\Core\CrewsApi;
use App\Core\GroupsApi;
use App\Core\MessagesApi;
use App\Core\MisconfiguredService;
use App\Core\SocialApi;
use App\Http\Controllers\Public\PasteViewController;
use App\Http\Middleware\StartSession;
use App\Providers\AppServiceProvider;
use App\Support\Nav\Nav;
use App\Support\SessionCount;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use RuntimeException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class CoreCallsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /**
     * @param  array<string, mixed>  $extra
     * @param  array<string, mixed>  $paste
     */
    private function serve(array $extra, array $paste = []): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste($paste + ['comment_count' => 1]),
            'viewer' => self::viewer(['can_comment' => true]),
            'content' => self::highlighted([[['tx', 'x']]]),
        ] + $extra));
    }

    public function test_a_member_paste_view_takes_its_first_comment_page_from_the_view_answer(): void
    {
        $this->signedIn();
        $this->serve(['comments' => ['items' => [self::comment(['body' => 'inline first page'])], 'next' => null]]);
        $page = $this->get('/p/'.self::ID)->assertOk();
        $this->assertStringContainsString('inline first page', (string) $page->getContent());
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/comments'));
        $sent = $this->coreRequests('GET /pastes/'.self::ID.'/view');
        $this->assertCount(1, $sent);
        $this->assertStringContainsString('comments='.PasteViewController::COMMENTS_PER_PAGE, $sent[0]->url());

        $this->serve(['comments' => null], ['comments_enabled' => false]);
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('comments', null);
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/comments'));
    }

    public function test_a_core_that_refuses_the_inline_page_gets_the_plain_view_and_a_comment_call(): void
    {
        $this->signedIn();
        $answer = ['paste' => self::paste(['comment_count' => 1]), 'viewer' => self::viewer(['can_comment' => true]), 'content' => self::highlighted([[['tx', 'x']]])];
        $this->core('GET /pastes/'.self::ID.'/view', static fn ($request) => str_contains($request->url(), 'comments=') ? self::coreError(400, 'bad_request') : Http::response($answer));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [self::comment(['body' => 'second call'])], 'next' => null]));
        $this->assertStringContainsString('second call', (string) $this->get('/p/'.self::ID)->assertOk()->getContent());
        $this->assertCount(2, $this->coreRequests('GET /pastes/'.self::ID.'/view'));
        $this->assertCount(1, $this->coreRequests('GET /pastes/'.self::ID.'/comments'));

        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(400, 'bad_request'));
        $this->get('/p/'.self::ID)->assertStatus(400);
    }

    public function test_a_guest_view_never_asks_for_comments_inline(): void
    {
        $this->serve([]);
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $this->get('/p/'.self::ID)->assertOk();
        $this->assertStringNotContainsString('comments=', $this->coreRequests('GET /pastes/'.self::ID.'/view')[0]->url());
        $this->assertCount(1, $this->coreRequests('GET /pastes/'.self::ID.'/comments'));
    }

    public function test_a_malformed_inline_comment_page_fails_closed(): void
    {
        $this->signedIn();
        $other = self::comment(['paste_id' => 'Zz9yX8wV7uT6']);
        foreach ([
            [['comments' => null], []],
            [['comments' => ['items' => [], 'next' => null]], ['comments_enabled' => false]],
            [['comments' => ['items' => [], 'next' => null, 'total' => 0]], []],
            [['comments' => ['items' => [$other], 'next' => null]], []],
            [['comments' => ['items' => array_fill(0, PasteViewController::COMMENTS_PER_PAGE + 1, self::comment()), 'next' => null]], []],
            [['comments' => 'none'], []],
        ] as [$extra, $paste]) {
            $this->serve($extra, $paste);
            $this->get('/p/'.self::ID)->assertStatus(503);
        }
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/comments'));
    }

    public function test_the_first_request_page_feeds_the_pending_count_without_a_second_call(): void
    {
        $this->signedIn();
        $this->core('GET /friends/requests', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /friends', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /friends/settings', Http::response(['requests' => 'everyone', 'list' => 'me', 'group_adds' => true]));
        $this->get('/friends/requests')->assertOk()->assertViewHas('counts', ['requests' => 0]);
        $this->get('/friends')->assertOk()->assertViewHas('counts', ['requests' => 0]);
        $this->assertCount(1, $this->coreRequests('GET /friends/requests'));
    }

    public function test_a_new_inbox_item_drops_the_session_crew_tag_and_a_quiet_counter_keeps_it(): void
    {
        $this->signedIn();
        $user = self::user()->id;
        $now = CarbonImmutable::now()->getTimestamp();
        $this->core('GET /me/counts', Http::response(['notifications' => 2, 'messages' => 0, 'groups' => 0, 'friend_requests' => 1, 'crew_requests' => 0]));
        $this->withSession([
            CrewsApi::TAG_SESSION => ['user' => $user, 'at' => $now, 'tag' => 'ink'],
            SocialApi::UNREAD_SESSION => ['user' => $user, 'at' => $now, 'unread' => 2],
        ]);
        $this->getJson('/inbox/count')->assertOk()->assertExactJson(['unread' => 2, 'messages' => 0, 'groups' => 0, 'friend_requests' => 1, 'crew_requests' => 0])->assertSessionHas(CrewsApi::TAG_SESSION);
        $this->assertCount(1, $this->coreRequests('GET /me/counts'));
        $this->core('GET /me/counts', Http::response(['notifications' => 3, 'messages' => 0, 'groups' => 0, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->getJson('/inbox/count')->assertOk()->assertJsonPath('unread', 3)->assertSessionMissing(CrewsApi::TAG_SESSION);
        $this->assertCount(2, $this->coreRequests('GET /me/counts'));
        $this->assertSame([], $this->coreRequests('GET /notifications/count'));
        $this->assertSame([], $this->coreRequests('GET /dm/unread'));
        $this->assertSame([], $this->coreRequests('GET /groups/unread'));
    }

    public function test_a_failing_count_is_remembered_for_its_window_and_retried_after_it(): void
    {
        $this->signedIn();
        $actor = Actor::user(self::user()->id, 'user', 'alice_01', '127.0.0.1');
        $session = app('session.store');
        $this->core('GET /me/counts', self::coreError(404, 'not_found'));
        $groups = app(GroupsApi::class);
        $messages = app(MessagesApi::class);
        $before = $this->metric('doxland_web_degraded_total', ['part' => 'core']);
        foreach ([1, 2, 3] as $view) {
            $this->assertNull($groups->recentUnread($session, $actor), (string) $view);
            $this->assertNull($messages->recentUnread($session, $actor), (string) $view);
        }
        $this->assertCount(2, $this->coreRequests('GET /me/counts'));
        $this->assertSame($before + 2, $this->metric('doxland_web_degraded_total', ['part' => 'core']));
        $session->put(GroupsApi::UNREAD_SESSION, ['user' => self::user()->id, 'at' => CarbonImmutable::now()->getTimestamp() - GroupsApi::UNREAD_TTL, 'count' => null]);
        $this->core('GET /me/counts', Http::response(['notifications' => 1, 'messages' => 5, 'groups' => 4, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->assertSame([4, 4], [$groups->recentUnread($session, $actor), $groups->recentUnread($session, $actor)]);
        $this->assertSame(5, $messages->recentUnread($session, $actor));
        $this->assertCount(3, $this->coreRequests('GET /me/counts'));

        config(['doxland.messages' => 'off']);
        MessagesApi::forgetUnread($session);
        $this->assertNull($messages->recentUnread($session, $actor));
        $this->assertCount(3, $this->coreRequests('GET /me/counts'));
        $session->put(GroupsApi::UNREAD_SESSION, ['user' => self::user()->id, 'at' => CarbonImmutable::now()->getTimestamp(), 'count' => GroupsApi::MAX_UNREAD + 1]);
        $this->assertFalse(SessionCount::read($session, GroupsApi::UNREAD_SESSION, self::user()->id, GroupsApi::UNREAD_TTL, GroupsApi::MAX_UNREAD));
        $this->assertFalse(SessionCount::read($session, GroupsApi::UNREAD_SESSION, '0199a2b4-0000-7000-8000-000000000000', GroupsApi::UNREAD_TTL, GroupsApi::MAX_UNREAD));
    }

    public function test_every_switch_refuses_a_malformed_value_and_reused_connections_follow_theirs(): void
    {
        foreach (AppServiceProvider::SWITCHES as $variable) {
            foreach (['on', 'off'] as $value) {
                AppServiceProvider::checkSwitch($value, $variable);
            }
            foreach (['yes', '1', 'ON', '', null] as $value) {
                try {
                    AppServiceProvider::checkSwitch($value, $variable);
                    $this->fail('accepted a malformed '.$variable);
                } catch (MisconfiguredService) {
                    $this->addToAssertionCount(1);
                }
            }
        }
        $this->assertSame('off', config('doxland.db_persistent'));
        $this->assertFalse(self::persistent(config('database.connections.pgsql.options')));
        foreach (['on' => true, 'off' => false] as $value => $persistent) {
            $_ENV['DOXLAND_DB_PERSISTENT'] = $_SERVER['DOXLAND_DB_PERSISTENT'] = $value;
            putenv('DOXLAND_DB_PERSISTENT='.$value);
            $this->assertSame($persistent, self::persistent(self::dig(require config_path('database.php'), 'connections', 'pgsql', 'options')));
        }
    }

    private static function persistent(mixed $options): bool
    {
        self::assertIsArray($options);

        return ($options[\PDO::ATTR_PERSISTENT] ?? null) === true;
    }

    public function test_a_failing_viewer_lookup_never_makes_a_page_public(): void
    {
        $route = Route::getRoutes()->getByName('tos');
        $this->assertNotNull($route);
        $request = Request::create('/tos');
        $request->setRouteResolver(static fn () => $route);
        $request->setLaravelSession(app('session.store'));
        $request->setUserResolver(static fn () => throw new RuntimeException('database gone'));
        $this->assertFalse(StartSession::isGuest($request));
        $before = $this->metric('doxland_web_degraded_total', ['part' => 'database']);
        $this->assertSame('private', Nav::floor($request));
        $this->assertSame($before + 1, $this->metric('doxland_web_degraded_total', ['part' => 'database']));

        $guest = Request::create('/tos');
        $guest->setRouteResolver(static fn () => $route);
        $this->assertSame('public', Nav::floor($guest));
    }
}
