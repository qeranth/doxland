<?php

declare(strict_types=1);

namespace App\Http\Controllers\Internal;

use App\Console\Commands\KeysRewrap;
use App\Http\Controllers\Controller;
use App\Support\Internal\Breakers;
use App\Support\Internal\CircuitBreaker;
use App\Support\Metrics;
use App\Support\ValkeyHealth;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class MetricsController extends Controller
{
    public function __invoke(Request $request, Metrics $metrics, Breakers $breakers, ValkeyHealth $valkey): Response
    {
        if ($request->server('REMOTE_ADDR') !== '127.0.0.1' || $request->headers->has('X-Forwarded-For') || $request->headers->has('Forwarded')) {
            abort(404);
        }
        $gauges = [];
        foreach ($breakers->all() as $service => $breaker) {
            $state = $breaker->state();
            foreach (CircuitBreaker::STATES as $candidate) {
                $gauges[] = ['name' => 'doxland_web_'.$service.'_breaker_state', 'labels' => ['state' => $candidate], 'value' => $candidate === $state ? 1 : 0];
            }
        }
        $gauges[] = ['name' => 'doxland_web_valkey_up', 'labels' => [], 'value' => $valkey->isUp() ? 1 : 0];
        foreach (KeysRewrap::gauges() as $gauge) {
            $gauges[] = $gauge;
        }

        return response($metrics->render($gauges), 200, ['Content-Type' => 'text/plain; version=0.0.4; charset=utf-8']);
    }
}
