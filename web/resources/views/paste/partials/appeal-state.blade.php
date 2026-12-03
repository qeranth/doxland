@use('App\View\Format')
@php
    $appealStatus = in_array($appeal->status, ['open', 'granted', 'denied', 'closed'], true) ? $appeal->status : 'closed';
    $appealWhen = $appealStatus === 'open' || $appeal->decidedAt === null ? $appeal->createdAt : $appeal->decidedAt;
@endphp
<x-notice :type="$appealStatus === 'denied' ? 'error' : ($appealStatus === 'granted' ? 'ok' : 'info')">{{ Format::rich('public.appeal.state.'.$appealStatus, ['when' => Format::timeTag($appealWhen)]) }}</x-notice>
@if (($appeal->decisionNote ?? '') !== '')
<p class="meta">{{ __('public.appeal.note') }}</p>
<div class="desc" dir="auto">{{ $appeal->decisionNote }}</div>
@endif
<p class="meta">@if (($offer ?? false) === true && $appealStatus !== 'open')<a href="{{ route('paste.appeal', ['id' => $appeal->pasteId]) }}">[&nbsp;{{ __('public.appeal.action') }}&nbsp;]</a> @endif<a href="{{ route('account.appeals') }}">[&nbsp;{{ __('public.appeal.all') }}&nbsp;]</a></p>
