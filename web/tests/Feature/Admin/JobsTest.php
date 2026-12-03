<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Core\Admin\Data\Job;
use App\Core\CoreUnavailable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class JobsTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function job(array $overrides = []): array
    {
        return array_merge([
            'id' => 17,
            'kind' => 'outbox.relay',
            'state' => 'dead',
            'attempts' => 8,
            'max_attempts' => 8,
            'run_at' => '2026-10-31T09:00:00Z',
            'last_error' => 'lease_expired',
            'created_at' => '2026-10-31T08:00:00Z',
            'finished_at' => '2026-10-31T09:05:00Z',
        ], $overrides);
    }

    public function test_admins_list_jobs_by_state_with_core_cursors(): void
    {
        Http::fake([
            self::CORE.'/mod/jobs?*' => Http::response(['items' => [self::job()], 'next' => 'AbCdEfGhIjKlMnOpQr']),
        ]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $response = $this->get('/admin/jobs')->assertOk();
        $this->assertSame('dead', $response->viewData('state'));
        $jobs = $response->viewData('jobs');
        $this->assertIsArray($jobs);
        $this->assertInstanceOf(Job::class, $jobs[0]);
        $this->assertSame('lease_expired', $jobs[0]->lastError);
        $this->assertSame('http://127.0.0.1/admin/jobs/status/dead/after/AbCdEfGhIjKlMnOpQr', $response->viewData('next'));
        Http::assertSent(static fn (Request $request): bool => str_contains($request->url(), '/mod/jobs?limit=50&state=dead'));

        $this->get('/admin/jobs/status/queued')->assertOk();
        $this->get('/admin/jobs/status/running/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        Http::assertSent(static fn (Request $request): bool => str_contains($request->url(), '/mod/jobs?limit=50&after=AbCdEfGhIjKlMnOpQr&state=running'));
        $this->get('/admin/jobs/status/done')->assertNotFound();
    }

    public function test_moderators_and_guests_never_see_the_job_pages(): void
    {
        $this->get('/admin/jobs')->assertNotFound();
        $this->signIn($this->staff('moderator', 'mod_ayse'));
        $this->get('/admin/jobs')->assertNotFound();
        $this->post('/admin/jobs/17/retry', ['confirm' => '1'])->assertNotFound();
        Http::assertNotSent(static fn (Request $request): bool => str_contains($request->url(), '/mod/jobs'));
    }

    public function test_retrying_a_dead_job_is_confirmed_audited_and_reported(): void
    {
        Http::fake([
            self::CORE.'/mod/jobs/17/retry' => Http::response(['job' => self::job(['state' => 'queued', 'attempts' => 0, 'last_error' => null, 'finished_at' => null])]),
        ]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/jobs/17/retry', [])->assertRedirect('/admin/jobs')->assertSessionHasErrors(['action' => 'tick the confirmation box first.']);
        Http::assertNotSent(static fn (Request $request): bool => str_contains($request->url(), '/retry'));

        $this->post('/admin/jobs/17/retry', ['confirm' => '1'])->assertRedirect('/admin/jobs/status/queued')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['admin.job.retry'], $this->auditActions());
        Http::assertSent(static fn (Request $request): bool => $request->method() === 'POST' && str_ends_with($request->url(), '/mod/jobs/17/retry') && $request->body() === '');
    }

    public function test_retry_conflicts_and_unknown_jobs_are_explained(): void
    {
        Http::fake([
            self::CORE.'/mod/jobs/18/retry' => Http::response(['error' => ['code' => 'invalid_transition', 'message' => 'x']], 409),
            self::CORE.'/mod/jobs/19/retry' => Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404),
        ]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/jobs/18/retry', ['confirm' => '1'])->assertRedirect('/admin/jobs')->assertSessionHasErrors('action');
        $this->post('/admin/jobs/19/retry', ['confirm' => '1'])->assertRedirect('/admin/jobs')->assertSessionHasErrors('action');
        $this->post('/admin/jobs/0/retry', ['confirm' => '1'])->assertNotFound();
        $this->post('/admin/jobs/abc/retry', ['confirm' => '1'])->assertNotFound();
        $this->post('/admin/jobs/1234567890123456789/retry', ['confirm' => '1'])->assertNotFound();
        $this->assertSame([], $this->auditActions());
    }

    public function test_job_payloads_are_validated(): void
    {
        foreach ([
            ['state' => 'done', 'finished_at' => null],
            ['state' => 'queued'],
            ['kind' => 'Bad Kind'],
            ['last_error' => 'Error: connection to 10.0.0.1 failed'],
            ['max_attempts' => 0],
            ['id' => 0],
        ] as $bad) {
            try {
                Job::fromArray(self::job($bad));
                $this->fail('accepted '.json_encode($bad));
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
        $job = Job::fromArray(self::job(['state' => 'running', 'finished_at' => null, 'last_error' => null]));
        $this->assertSame('running', $job->state);
    }
}
