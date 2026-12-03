<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\Data\TrendingPage;
use App\Http\Controllers\Controller;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class TrendingController extends Controller
{
    public const LIMIT = 50;

    public function __construct(private readonly CoreClient $core) {}

    public function __invoke(Request $request): Response
    {
        $response = $this->core->get('/trending', ['limit' => self::LIMIT], Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        $trending = TrendingPage::fromArray($response->json, self::LIMIT);

        return response()->view('trending', [
            'trending' => $trending,
            'computedAt' => $trending->computedAt,
            'items' => $trending->items,
        ]);
    }
}
