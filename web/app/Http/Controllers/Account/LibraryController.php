<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Appeal;
use App\Core\Data\Bookmark;
use App\Core\Data\Page;
use App\Http\Controllers\Controller;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class LibraryController extends Controller
{
    public const PAGE_SIZE = 50;

    public function __construct(private readonly CoreClient $core) {}

    public function bookmarks(Request $request, ?string $cursor = null): View
    {
        $actor = Actor::fromRequest($request);
        $page = Page::fromArray($this->list('/account/bookmarks', $cursor, $actor), Bookmark::listFrom(...));
        if (count($page->items) > self::PAGE_SIZE) {
            throw CoreUnavailable::malformed('items');
        }

        return view('account.bookmarks', [
            'bookmarks' => $page->items,
            'next' => $page->next === null ? null : route('account.bookmarks.after', ['cursor' => $page->next]),
            'first' => $cursor === null,
            'max' => Bookmark::MAX_PER_USER,
        ]);
    }

    public function appeals(Request $request, ?string $cursor = null): View
    {
        $actor = Actor::fromRequest($request);
        $page = Page::fromArray($this->list('/account/appeals', $cursor, $actor), static fn (array $items): array => Appeal::listFrom($items));
        foreach ($page->items as $appeal) {
            if ($appeal->ownerName !== $actor->username) {
                throw CoreUnavailable::malformed('appeal');
            }
        }

        return view('account.appeals', [
            'appeals' => $page->items,
            'next' => $page->next === null ? null : route('account.appeals.after', ['cursor' => $page->next]),
            'first' => $cursor === null,
        ]);
    }

    /** @return array<string, mixed> */
    private function list(string $path, ?string $cursor, Actor $actor): array
    {
        $query = ['limit' => self::PAGE_SIZE] + ($cursor === null ? [] : ['after' => $cursor]);
        $response = $this->core->get($path, $query, $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return $response->json;
    }
}
