<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use App\Core\Data\SearchPage;
use App\Http\Controllers\Controller;
use App\Support\Http\FormBack;
use App\Support\KindFilter;
use App\View\Text;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;

final class SearchController extends Controller
{
    public const PER_PAGE = 20;

    public function __construct(private readonly CoreClient $core) {}

    public static function normalise(mixed $raw): ?string
    {
        if (! is_string($raw) || mb_strlen($raw) > 2000 || ! mb_check_encoding($raw, 'UTF-8')) {
            return null;
        }
        $query = preg_replace('/[\x00-\x1F\x7F]/', '', $raw) ?? '';
        $query = preg_replace('/[\x{061C}\x{200E}\x{200F}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u', '', $query) ?? '';
        $query = str_replace(['/', '\\'], ' ', $query);
        $query = trim(preg_replace('/\s+/u', ' ', $query) ?? '');
        $length = mb_strlen($query);
        if ($length < 2 || $length > 100 || $query === '..') {
            return null;
        }

        return $query;
    }

    public function form(): Response
    {
        return response()->view('search.form', ['query' => '', 'kind' => null]);
    }

    public function submit(Request $request): BaseResponse|RedirectResponse
    {
        $query = self::normalise($request->request->get('q'));
        if ($query === null) {
            return FormBack::to($request, route('search'), ['q' => Text::get('public.errors.search_query')], [], fn (): Response => $this->form());
        }

        return redirect()->to(self::url($query, Kind::parse($request->request->get('kind'))), 303);
    }

    public function results(Request $request, string $query, ?string $cursor = null): BaseResponse|RedirectResponse
    {
        return $this->search($request, $query, null, $cursor);
    }

    public function kind(Request $request, string $query, string $kind, ?string $cursor = null): BaseResponse|RedirectResponse
    {
        return $this->search($request, $query, Kind::parse($kind) ?? throw CoreFailure::notFound(), $cursor);
    }

    public static function url(string $query, ?Kind $kind = null): string
    {
        return url('/search/'.rawurlencode($query).($kind === null ? '' : '/kind/'.$kind->value));
    }

    private function search(Request $request, string $query, ?Kind $kind, ?string $cursor): BaseResponse|RedirectResponse
    {
        $normalised = self::normalise($query);
        if ($normalised === null) {
            throw CoreFailure::notFound();
        }
        if ($normalised !== $query) {
            return redirect()->to(self::url($normalised, $kind), 301);
        }

        $params = ['q' => $query, 'limit' => self::PER_PAGE];
        if ($kind !== null) {
            $params['kind'] = $kind->value;
        }
        if ($cursor !== null) {
            $params['after'] = $cursor;
        }
        $response = $this->core->get('/search', $params, Actor::fromRequest($request));
        if ($response->status === 422) {
            return FormBack::to($request, route('search'), ['q' => Text::get('public.errors.search_query')], [], fn (): Response => $this->form());
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $results = SearchPage::fromArray($response->json);
        if (count($results->hits) > self::PER_PAGE) {
            throw CoreUnavailable::malformed('items');
        }
        $pastes = $results->pastes();
        KindFilter::check($kind, $pastes->items);

        return response()->view('search.results', [
            'query' => $query,
            'page' => $pastes,
            'hits' => $results->hits,
            'snippets' => $results->snippets(),
            'mode' => $results->mode,
            'isFirst' => $cursor === null,
            'next' => $results->next !== null ? self::url($query, $kind).'/after/'.$results->next : null,
            'kind' => $kind?->value,
            'kindFilter' => KindFilter::links($kind, static fn (?Kind $other): string => self::url($query, $other)),
        ]);
    }
}
