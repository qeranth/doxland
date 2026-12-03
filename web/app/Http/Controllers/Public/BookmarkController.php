<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Http\Controllers\Controller;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class BookmarkController extends Controller
{
    public function __construct(private readonly CoreClient $core) {}

    public function store(Request $request, string $id): RedirectResponse
    {
        return $this->change($request, $id, 'bookmark', 'public.bookmark.added');
    }

    public function destroy(Request $request, string $id): RedirectResponse
    {
        return $this->change($request, $id, 'unbookmark', 'public.bookmark.removed');
    }

    private function change(Request $request, string $id, string $action, string $done): RedirectResponse
    {
        $response = $this->core->post('/pastes/'.$id.'/'.$action, [], Actor::fromRequest($request));
        $notice = match (true) {
            $response->status === 204 => ['type' => 'ok', 'text' => Text::get($done)],
            $response->status === 409 && $response->errorCode() === 'limit_reached' => ['type' => 'error', 'text' => Text::get('public.bookmark.limit', ['max' => 1000])],
            $response->status === 429 => ['type' => 'error', 'text' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)])],
            default => throw CoreFailure::from($response),
        };
        $request->session()->flash('notice', $notice);
        if ($action === 'unbookmark' && $request->request->get('return') === 'bookmarks') {
            return redirect()->route('account.bookmarks', [], 303);
        }

        return redirect()->route('paste.show', ['id' => $id], 303);
    }
}
