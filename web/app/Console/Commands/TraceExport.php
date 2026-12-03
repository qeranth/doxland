<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Support\Metrics;
use App\Support\Tracing\OtlpExporter;
use App\Support\Tracing\SpanQueue;
use Illuminate\Console\Command;
use Illuminate\Support\Sleep;

final class TraceExport extends Command
{
    public const INTERVAL_MS = 5000;

    private const STEP_MS = 100;

    protected $signature = 'doxland:trace-export {--once : export at most one batch and exit}';

    protected $description = 'Export sampled spans from the web span queue to DOXLAND_OTLP_ENDPOINT as OTLP/HTTP JSON';

    private bool $stopping = false;

    public function handle(OtlpExporter $exporter, SpanQueue $queue, Metrics $metrics): int
    {
        if (! $exporter->enabled()) {
            $this->info('trace export disabled: DOXLAND_OTLP_ENDPOINT is not set');

            return self::SUCCESS;
        }
        $this->trap([SIGTERM, SIGINT], function (): void {
            $this->stopping = true;
        });
        $once = (bool) $this->option('once');
        do {
            $spans = $queue->pop(SpanQueue::BATCH);
            if ($spans !== [] && ! $exporter->export($spans)) {
                $metrics->increment('doxland_web_trace_spans_dropped_total', [], count($spans));
            }
            if ($once) {
                break;
            }
            if (count($spans) < SpanQueue::BATCH) {
                for ($waited = 0; $waited < self::INTERVAL_MS && ! $this->stopping; $waited += self::STEP_MS) {
                    Sleep::for(self::STEP_MS)->milliseconds();
                }
            }
        } while (! $this->stopping);

        return self::SUCCESS;
    }
}
