<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Data\Job;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class JobController extends AdminController
{
    public function index(Request $request, string $state = 'dead', ?string $cursor = null): View
    {
        $listed = match ($state) {
            'dead', 'queued', 'running' => $state,
            default => abort(404),
        };
        $page = $this->moderation->jobs($this->actor($request), $listed, $cursor);

        return $this->page('admin.jobs', [
            'state' => $listed,
            'jobs' => $page->items,
            'next' => $page->next === null ? null : route('admin.jobs.after', ['state' => $listed, 'cursor' => $page->next]),
        ], $request);
    }

    public function retry(Request $request, string $id): RedirectResponse
    {
        if (preg_match('/\A[1-9][0-9]{0,17}\z/', $id) !== 1) {
            abort(404);
        }
        if (! FormInput::confirmed($request)) {
            return $this->fail('admin.jobs', [], Text::get('validation.codes.confirm_required'));
        }
        $response = $this->moderation->retryJob($this->actor($request), (int) $id);
        if ($response->status === 200) {
            $job = Job::fromArray(Json::object($response->json, 'job'));
            if ($job->id !== (int) $id) {
                throw CoreUnavailable::malformed('job');
            }
            $this->record($request, 'job.retry', 'job', (string) $job->id, ['kind' => $job->kind, 'state' => $job->state]);

            return $this->done($request, 'admin.jobs.status', ['state' => $job->state === 'running' ? 'running' : 'queued'], Text::get('admin.jobs.retried'));
        }
        if ($response->status === 404) {
            return $this->fail('admin.jobs', [], Text::get('admin.jobs.not_found'));
        }
        if ($response->status === 409) {
            return $this->fail('admin.jobs', [], Text::get('admin.jobs.not_dead'));
        }

        throw CoreFailure::from($response);
    }
}
