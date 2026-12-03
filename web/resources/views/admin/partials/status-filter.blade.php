@php
    $names = is_array($labels ?? null) ? $labels : [];
@endphp
<nav class="panel-filter" aria-label="{{ __('admin.common.filter') }}">
<ul>
@foreach ($statuses as $value => $target)
<li><a href="{{ $target }}" @if (($current ?? null) === $value) aria-current="page" @endif>[&nbsp;{{ is_string($names[$value] ?? null) ? $names[$value] : $value }}&nbsp;]</a></li>
@endforeach
</ul>
</nav>
