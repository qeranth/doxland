@use('App\View\Format')
@if ($invariants->state === 'ok')
<span class="notice-ok">[&nbsp;{{ __('admin.payments.invariants.ok') }}&nbsp;]</span>
@elseif ($invariants->state === 'failed')
<span class="tag-danger">[&nbsp;{{ trans_choice('admin.payments.invariants.failed', $invariants->violations, ['count' => Format::number($invariants->violations)]) }}&nbsp;]</span> <span class="meta">{{ $invariants->acknowledged ? __('admin.payments.invariants.acknowledged') : __('admin.payments.invariants.paused') }}</span>
@else
<span class="meta">{{ __('admin.payments.invariants.unknown') }}</span>
@endif
@if ($invariants->lastRunAt !== null)
<span class="meta">· {{ Format::rich('admin.payments.invariants.last_run', ['time' => Format::timeTag($invariants->lastRunAt)]) }}</span>
@endif
