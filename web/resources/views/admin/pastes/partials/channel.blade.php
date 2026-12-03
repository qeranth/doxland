@use('App\View\Format')
@php
    $channelState = $paste->channel;
    $suppressed = $channelState !== null && $channelState->suppressed;
    $announcement ??= null;
@endphp
@if ($part === 'state')
<x-table :caption="__('admin.pastes.channel.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.pastes.channel.verdict') }}</th><td>@if ($channelState?->verdict !== null)<span @class(['tag-danger' => $channelState->verdict === 'flagged', 'notice-ok' => $channelState->verdict === 'clean'])>{{ __('admin.pastes.channel.verdicts.'.$channelState->verdict) }}</span>@else<span class="meta">{{ __('admin.pastes.channel.no_verdict') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.channel.suppression') }}</th><td>@if ($suppressed)<span class="tag-danger">{{ __('admin.pastes.channel.suppressed') }}</span>@else{{ __('admin.pastes.channel.not_suppressed') }}@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.channel.announcement') }}</th><td>@if ($announcement !== null){{ __('admin.channel.states.'.$announcement->state) }}@if ($announcement->reason !== null) <span class="meta">· {{ __('admin.channel.reasons.'.$announcement->reason) }}</span>@endif @if ($announcement->postedAt !== null)<span class="meta">· {{ Format::timeTag($announcement->postedAt) }}</span>@endif @if ($announcement->messageUrl !== null) <a href="{{ $announcement->messageUrl }}" rel="noopener noreferrer">[&nbsp;{{ __('admin.channel.message') }}&nbsp;]</a>@endif @else<span class="meta">{{ __('admin.pastes.channel.no_announcement') }}</span>@endif</td></tr>
</tbody>
</x-table>
@elseif ($paste->status !== 'deleted')
<form method="post" action="{{ url('/admin/channel/pastes/'.rawurlencode($paste->id).'/'.($suppressed ? 'unsuppress' : 'suppress')) }}" class="pform" id="channel">
@csrf
<p class="hint">{{ __('admin.pastes.channel.hint') }}</p>
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'channel'])
<div class="after acts"><x-button data-confirm="{{ $suppressed ? __('admin.pastes.channel.unsuppress_confirm', ['id' => $paste->id]) : __('admin.pastes.channel.suppress_confirm', ['id' => $paste->id]) }}">{{ $suppressed ? __('admin.pastes.channel.unsuppress') : __('admin.pastes.channel.suppress') }}</x-button></div>
</div>
</form>
@endif
