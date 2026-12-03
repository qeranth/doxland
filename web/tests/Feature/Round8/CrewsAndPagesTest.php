<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Lang;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class CrewsAndPagesTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ROUND8_CODES = ['friend_cannot_request', 'dm_device_conflict', 'dm_prekey_served', 'group_cannot_add', 'group_rotation_due',
        'group_epoch_conflict', 'group_devices_changed', 'group_state_reused', 'group_log_conflict', 'group_state_conflict', 'group_full',
        'group_limit', 'groups_suspended', 'messages_off', 'prefetch_refused'];

    private const CREW = '0199a2b4-0000-7000-8000-0000000000e1';

    private const GID = 'AbCdEfGhIjKlMnOpQrStUg';

    private function signedIn(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
    }

    /**
     * @param  array<string, mixed>  $viewer
     * @return array<string, mixed>
     */
    private static function loaded(array $viewer = []): array
    {
        return [
            'crew' => ['crew_id' => self::CREW, 'tag' => 'ink', 'name' => 'Ink Club', 'description' => 'we write', 'members' => 3, 'created_at' => '2026-10-01T09:00:00Z', 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'],
            'viewer' => $viewer + ['role' => null, 'invited' => false, 'requested' => false, 'can_ask' => true, 'has_key' => false, 'has_grant' => false]
                + (($viewer['role'] ?? null) === null ? ['key_epoch' => null, 'rotation_due' => null] : ['key_epoch' => 1, 'rotation_due' => false]),
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function chat(array $overrides = []): array
    {
        return $overrides + ['gid' => self::GID, 'family' => 'crew', 'crew_tag' => 'ink', 'role' => 'member', 'state' => 'member', 'members' => 3, 'epoch' => 1,
            'state_version' => 0, 'unread' => true, 'muted' => false, 'rotation_due' => false, 'activity_minute' => '2026-11-08T10:00:00Z', 'log_head' => 3, 'next_seq' => 5, 'devices_version' => 2];
    }

    /** @return array<string, mixed> */
    private static function friend(string $username, ?string $crew): array
    {
        return ['user' => ['username' => $username, 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => $crew === null ? null : ['tag' => $crew]], 'since_day' => '2026-11-01'];
    }

    public function test_the_crew_chat_opens_only_for_members_of_an_active_crew(): void
    {
        $this->get('/crew/ink/chat')->assertRedirect();
        $this->signedIn();
        $this->core('GET /crews/ink', Http::response(self::loaded()));
        $this->get('/crew/ink/chat')->assertNotFound();
        $this->assertSame([], $this->coreRequests('GET /crews/ink/chat'));

        $this->core('GET /crews/ink', Http::response(self::loaded(['role' => 'member', 'can_ask' => false, 'has_key' => true, 'has_grant' => true])));
        $this->core('GET /crews/ink/chat', Http::response(['gid' => self::GID]));
        $this->core('GET /groups/'.self::GID, Http::response(self::chat()));
        $page = $this->get('/crew/ink/chat')->assertOk()->assertViewIs('crew.chat')->assertHeader('X-Robots-Tag', 'noindex');
        $this->assertSame(self::GID, self::dig($page->viewData('group'), 'gid'));
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $page->headers->get('Content-Security-Policy'));

        $this->core('GET /groups/'.self::GID, Http::response(self::chat(['crew_tag' => 'pen'])));
        $this->get('/crew/ink/chat')->assertStatus(503);
        $this->core('GET /groups/'.self::GID, Http::response(self::chat(['family' => 'group', 'crew_tag' => null])));
        $this->get('/crew/ink/chat')->assertStatus(503);
        $this->core('GET /crews/ink/chat', self::coreError(403, 'crew_not_member'));
        $this->get('/crew/ink/chat')->assertNotFound();
        $this->core('GET /crews/ink/chat', Http::response(['gid' => 'nope']));
        $this->get('/crew/ink/chat')->assertStatus(503);
        config(['doxland.messages' => 'off']);
        $this->get('/crew/ink/chat')->assertStatus(503);
    }

    public function test_crew_admins_get_friends_without_a_crew_to_invite(): void
    {
        $this->signedIn();
        $this->core('GET /crews/ink', Http::response(self::loaded(['role' => 'admin', 'can_ask' => false, 'has_key' => true, 'has_grant' => true])));
        $this->core('GET /crews/ink/members', Http::response(['items' => [], 'next' => null, 'invites' => [], 'requests' => []]));
        $this->core('GET /friends', Http::response(['items' => [self::friend('bob_02', null), self::friend('carol_03', 'pen'), self::friend('dave_04', null)], 'next' => null]));
        $page = $this->get('/crew/ink/members')->assertOk()->assertViewIs('crew.members');
        $this->assertSame(['bob_02', 'dave_04'], self::usernames($page->viewData('friends')));
        $this->assertSame('limit=50&for=crew', parse_url($this->coreRequests('GET /friends')[0]->url(), PHP_URL_QUERY));

        $this->core('GET /crews/ink', Http::response(self::loaded(['role' => 'member', 'can_ask' => false, 'has_key' => true, 'has_grant' => true])));
        $this->core('GET /crews/ink/members', Http::response(['items' => [], 'next' => null]));
        $this->get('/crew/ink/members')->assertOk()->assertViewHas('friends', []);
        $this->assertCount(1, $this->coreRequests('GET /friends'));
    }

    public function test_crew_reports_accept_targeting_a_person(): void
    {
        $this->signedIn();
        $this->core('GET /crews/ink', Http::response(self::loaded()));
        $this->core('POST /reports', Http::response(['id' => 'x'], 201));
        $this->post('/crew/ink/report', ['reason' => 'targeting', 'details' => ''])->assertRedirect('/crew/ink');
        $this->assertSame('targeting', $this->coreBody($this->coreRequests('POST /reports')[0])['reason']);
    }

    public function test_the_rules_page_is_a_cacheable_public_page(): void
    {
        $this->get('/rules')->assertOk()->assertViewIs('pages.rules')->assertHeader('Cache-Control', 'no-cache, private');
        $this->get('/rules?x=1')->assertStatus(301);
    }

    public function test_every_round_8_code_and_crew_refusal_has_words_in_both_source_languages(): void
    {
        $source = (string) file_get_contents(dirname(base_path()).'/core/crates/doxland-store/src/crews/mod.rs');
        $this->assertSame(1, preg_match('/pub const fn code\(self\) -> &\'static str \{(.*?)\n    \}/s', $source, $block));
        preg_match_all('/=> "([a-z_]+)"/', $block[1] ?? '', $codes);
        $this->assertNotEmpty($codes[1]);
        $answeredByTheirOwnPage = ['not_found', 'duplicate_report'];
        foreach (['en', 'tr'] as $locale) {
            foreach (array_diff([...self::ROUND8_CODES, ...$codes[1]], $answeredByTheirOwnPage) as $code) {
                $this->assertTrue(Lang::has('common.errors.codes.'.$code, $locale, false) || Lang::has('validation.codes.'.$code, $locale, false), $locale.' '.$code);
            }
        }
    }
}
