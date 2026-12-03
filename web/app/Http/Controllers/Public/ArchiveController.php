<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Http\Controllers\Controller;
use App\Support\KindFilter;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class ArchiveController extends Controller
{
    public const PER_PAGE = 50;

    public function __construct(private readonly CoreClient $core) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        return $this->page($request, null, $cursor);
    }

    public function kind(Request $request, string $kind, ?string $cursor = null): Response
    {
        return $this->page($request, Kind::parse($kind) ?? throw CoreFailure::notFound(), $cursor);
    }

    public static function url(?Kind $kind, ?string $cursor = null): string
    {
        return match (true) {
            $kind === null && $cursor === null => route('archive'),
            $kind === null => route('archive.after', ['cursor' => $cursor]),
            $cursor === null => route('archive.kind', ['kind' => $kind->value]),
            default => route('archive.kind.after', ['kind' => $kind->value, 'cursor' => $cursor]),
        };
    }

    private function page(Request $request, ?Kind $kind, ?string $cursor): Response
    {
        $query = ['limit' => self::PER_PAGE];
        if ($kind !== null) {
            $query['kind'] = $kind->value;
        }
        if ($cursor !== null) {
            $query['after'] = $cursor;
        }
        $response = $this->core->get('/archive', $query, Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, PasteMeta::listFrom(...));
        if (count($page->items) > self::PER_PAGE) {
            throw CoreUnavailable::malformed('items');
        }
        KindFilter::check($kind, $page->items);

        return response()->view('archive', [
            'page' => $page,
            'isFirst' => $cursor === null,
            'next' => $page->next !== null ? self::url($kind, $page->next) : null,
            'kind' => $kind?->value,
            'kindFilter' => KindFilter::links($kind, static fn (?Kind $other): string => self::url($other)),
        ]);
    }
}
