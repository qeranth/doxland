@extends('layouts.site')

@section('title', __('account.telegram.widget_title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'account')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'telegram'])
<h3>{{ __('account.telegram.widget_title') }}</h3>
<form method="post" action="{{ $action }}" class="pform" data-telegram-widget data-nav="reload">
@csrf
<p class="status-line" data-telegram-widget-status role="status">{{ __('account.telegram.widget_working') }}</p>
<noscript><x-notice type="error">{{ __('account.telegram.widget_nojs') }}</x-notice></noscript>
</form>
<p class="actions"><a href="{{ route('account.telegram') }}">[&nbsp;{{ __('account.telegram.back') }}&nbsp;]</a></p>
</div>
@endsection
