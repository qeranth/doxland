<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Core\Admin\Data\Report;
use App\Core\CrewsApi;
use App\Core\Data\ModGroup;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class AdminGroupsTest extends TestCase
{
    use ReadsViews;
    use RefreshDatabase;
    use UsesAccounts;

    private const GID = 'AbCdEfGhIjKlMnOpQrStUg';

    protected function setUp(): void
    {
        parent::setUp();
        $this->coreService('GET /mod/stats', Http::response(self::statsJson()));
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function modGroup(array $overrides = []): array
    {
        return $overrides + ['gid' => self::GID, 'family' => 'group', 'crew_tag' => null, 'state' => 'active', 'members' => 12, 'created_day' => '2026-11-02',
            'reports_open' => 1, 'messages_per_day' => array_fill(0, 30, 3)];
    }

    /** @return array<string, mixed> */
    private static function report(): array
    {
        return ['id' => '0199a2b4-0000-7000-8000-0000000000f1', 'paste_id' => null, 'comment_id' => null, 'group_id' => self::GID, 'reason' => 'targeting',
            'details' => '', 'reporter_id' => null, 'anonymous' => false, 'status' => 'open', 'created_at' => '2026-11-08T10:00:00Z', 'resolved_at' => null,
            'resolved_by' => null, 'resolution_note' => null];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function crew(string $tag = 'ink', array $overrides = []): array
    {
        return $overrides + ['crew_id' => '0199a2b4-0000-7000-8000-0000000000e1', 'tag' => $tag, 'name' => 'Ink Club', 'description' => '', 'members' => 2,
            'created_at' => '2026-10-01T09:00:00Z', 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'];
    }

    public function test_staff_read_groups_and_only_what_the_server_knows(): void
    {
        $this->get('/admin/groups')->assertNotFound();
        $this->signIn($this->makeUser());
        $this->get('/admin/groups')->assertNotFound();
        $this->signIn($this->staff());
        $this->coreService('GET /mod/groups', Http::response(['items' => [self::modGroup()], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $list = $this->get('/admin/groups')->assertOk()->assertViewIs('admin.groups.index');
        $this->assertSame('http://127.0.0.1/admin/groups/after/AbCdEfGhIjKlMnOpQr', $list->viewData('next'));
        $this->coreService('GET /mod/groups/'.self::GID, Http::response(['group' => self::modGroup(), 'reports' => [[
            'report' => self::report(), 'items' => [['kind' => 'message', 'verified' => true, 'from' => ['username' => 'bob_02', 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => null], 'minute' => '2026-11-08T09:59:00Z']],
        ]]]));
        $show = $this->get('/admin/groups/'.self::GID)->assertOk()->assertViewIs('admin.groups.show');
        $this->assertSame(self::GID, $this->viewObject($show, 'group', ModGroup::class)->gid);
        $this->assertTrue(self::dig($show->viewData('reports'), 0, 'items', 0, 'verified'));
        $report = self::dig($show->viewData('reports'), 0, 'report');
        $this->assertInstanceOf(Report::class, $report);
        $this->assertSame('group', $report->target());

        foreach ([
            ['group' => self::modGroup(['messages_per_day' => array_fill(0, 29, 1)]), 'reports' => []],
            ['group' => self::modGroup(['family' => 'crew']), 'reports' => []],
            ['group' => self::modGroup(['gid' => 'ZyXwVuTsRqPoNmLkJiHgFw']), 'reports' => []],
            ['group' => self::modGroup() + ['name' => 'leak'], 'reports' => []],
            ['group' => self::modGroup(), 'reports' => [['report' => self::report(), 'items' => []]]],
            ['group' => self::modGroup(), 'reports' => [['report' => ['reason' => 'mean'] + self::report(), 'items' => [['kind' => 'state', 'verified' => false, 'from' => null, 'minute' => null]]]]],
            ['group' => self::modGroup(), 'reports' => [['report' => ['group_id' => 'ZyXwVuTsRqPoNmLkJiHgFw'] + self::report(), 'items' => [['kind' => 'state', 'verified' => false, 'from' => null, 'minute' => null]]]]],
        ] as $broken) {
            $this->coreService('GET /mod/groups/'.self::GID, Http::response($broken));
            $this->get('/admin/groups/'.self::GID)->assertStatus(503);
        }
        $this->coreService('GET /mod/groups/'.self::GID, Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/admin/groups/'.self::GID)->assertNotFound();
    }

    public function test_closing_a_group_and_suspending_an_account_need_an_admin_a_reason_and_a_confirmation(): void
    {
        $member = $this->makeUser('bob_02');
        $this->signIn($this->staff());
        $this->post('/admin/groups/'.self::GID.'/close', ['reason' => 'targeting a person', 'confirm' => '1'])->assertNotFound();
        $admin = $this->staff('admin', 'root_admin');
        $this->signIn($admin);
        $this->post('/admin/groups/'.self::GID.'/close', ['reason' => 'targeting a person'])->assertSessionHasErrors('action');
        $this->post('/admin/groups/'.self::GID.'/close', ['confirm' => '1'])->assertSessionHasErrors('action');
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/groups/'.self::GID.'/close'));
        $this->coreService('POST /mod/groups/'.self::GID.'/close', Http::response(['state' => 'closed']));
        $this->post('/admin/groups/'.self::GID.'/close', ['reason' => 'targeting a person', 'confirm' => '1'])->assertRedirect('/admin/groups/'.self::GID)->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['reason' => 'targeting a person'], $this->serviceRequests('core', 'POST /mod/groups/'.self::GID.'/close')[0]->data());
        $this->assertContains('admin.group.close', $this->auditActions());

        $this->coreService('POST /mod/group-suspensions/'.$member->id.'/suspend', Http::response(['suspended' => true]));
        $this->post('/admin/users/bob_02/groups/suspend', ['reason' => 'spam invitations', 'confirm' => '1'])->assertRedirect('/admin/users/bob_02');
        $this->assertContains('admin.group.suspend', $this->auditActions());
        $this->coreService('POST /mod/group-suspensions/'.$member->id.'/lift', Http::response(['error' => ['code' => 'not_suspended', 'message' => 'x']], 409));
        $this->post('/admin/users/bob_02/groups/lift', ['reason' => 'appeal granted', 'confirm' => '1'])->assertRedirect('/admin/users/bob_02')->assertSessionHasErrors('action');
        $this->post('/admin/users/bob_02/groups/ban', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();
        $this->post('/admin/users/nobody_9/groups/suspend', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();
    }

    public function test_the_staff_crew_list_filters_pages_and_searches_by_prefix(): void
    {
        $this->signIn($this->staff());
        $this->coreService('GET /mod/crews', static fn ($request) => Http::response(match (true) {
            str_contains($request->url(), 'status=held') => ['items' => [self::crew('ink', ['text_state' => 'held']), self::crew('pen', ['text_state' => 'checking'])], 'next' => null],
            str_contains($request->url(), 'status=hidden') => ['items' => [self::crew('ink')], 'next' => null],
            str_contains($request->url(), 'status=reported') => ['items' => [self::crew('ink') + ['reports_open' => 2]], 'next' => null],
            default => ['items' => [self::crew('ink') + ['reports_open' => 0], self::crew('pen')], 'next' => 'AbCdEfGhIjKlMnOpQr'],
        }));
        $all = $this->get('/admin/crews')->assertOk()->assertViewIs('admin.crews.index');
        $this->assertSame(0, self::dig($all->viewData('items'), 0, 'reports'));
        $this->assertNull(self::dig($all->viewData('items'), 1, 'reports'));
        $this->assertSame('http://127.0.0.1/admin/crews/after/AbCdEfGhIjKlMnOpQr', $all->viewData('next'));
        $this->assertSame('limit='.CrewsApi::MOD_PAGE, parse_url($this->serviceRequests('core', 'GET /mod/crews')[0]->url(), PHP_URL_QUERY));
        $held = $this->get('/admin/crews/status/held')->assertOk()->assertViewHas('status', 'held');
        $heldItems = $held->viewData('items');
        $this->assertIsArray($heldItems);
        $this->assertCount(2, $heldItems);
        $this->get('/admin/crews/status/hidden')->assertStatus(503);
        $this->get('/admin/crews/status/reported')->assertOk();
        $this->get('/admin/crews/status/gone')->assertNotFound();

        $this->coreService('GET /mod/crews/search/in', Http::response(['items' => [self::crew('ink')], 'next' => null]));
        $this->get('/admin/crews/search/in')->assertOk()->assertViewHas('prefix', 'in');
        $this->coreService('GET /mod/crews/search/in', Http::response(['items' => [self::crew('pen')], 'next' => null]));
        $this->get('/admin/crews/search/in')->assertStatus(503);
        $this->get('/admin/crews/search/IN')->assertNotFound();
        $this->get('/admin/crews/search/toolong')->assertNotFound();
        $this->post('/admin/crews/search', ['tag' => ' In '])->assertRedirect('/admin/crews/search/in');
        $this->post('/admin/crews/search', ['tag' => '9x'])->assertRedirect('/admin/crews')->assertSessionHasErrors();
    }
}
