$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
function Finish($kind, $fields = @{}) {
    $fields.kind = $kind
    [Console]::WriteLine((ConvertTo-Json -InputObject $fields -Compress -Depth 5))
    exit 0
}
function State($element) {
    $toggle = $null
    $selected = $null
    $pattern = $null
    if ($element.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
        $toggle = $pattern.Current.ToggleState.ToString()
    }
    if ($element.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
        $selected = $pattern.Current.IsSelected
    }
    return @{ toggle_state = $toggle; is_selected = $selected }
}
function ReadValue($element) {
    $value = State $element
    if ($action -eq 'select' -and $null -ne $value.is_selected) { return $value.is_selected.ToString() }
    if ($null -ne $value.toggle_state) { return $value.toggle_state }
    if ($null -ne $value.is_selected) { return $value.is_selected.ToString() }
}
function CheckName([string]$name) {
    foreach ($term in $denied) {
        if ($name.IndexOf($term, [StringComparison]::OrdinalIgnoreCase) -ge 0) { Finish forbidden }
    }
}
function TypeName($element) {
    return $element.Current.ControlType.ProgrammaticName.Substring(12)
}
function CheckWindow {
    if ($env:JARVIS_CU_TITLE) {
        $frame = [Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new([long]$env:JARVIS_CU_FRAME))
        if (!$frame -or ![string]::Equals($frame.Current.Name, $env:JARVIS_CU_TITLE, [StringComparison]::Ordinal)) { Finish forbidden }
    }
    $current = [Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if (!$current -or $current.Current.ProcessId -ne $ownerId -or !$current.Equals($root)) { Finish forbidden }
}
try {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $hwnd = [IntPtr]::new([long]$env:JARVIS_CU_HWND)
    $ownerId = [int]$env:JARVIS_CU_PID
    $root = [Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if (!$root) { Finish missing }
    if ($root.Current.ProcessId -ne $ownerId) { Finish forbidden }
    $action = $env:JARVIS_CU_ACTION
    $wanted = $env:JARVIS_CU_CONTROL_NAME
    $wantedType = $env:JARVIS_CU_CONTROL_TYPE
    $denied = $env:JARVIS_CU_DENIED.Split('|')
    if ($action -ne 'inspect') { CheckName $wanted }
    $writable = $env:JARVIS_CU_WRITABLE.Split('|')
    $types = $writable + @('Hyperlink','Edit','TreeItem','Spinner','SplitButton')
    $conditions = foreach ($type in $types) {
        [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::$type)
    }
    $filter = [Windows.Automation.OrCondition]::new([Windows.Automation.Condition[]]$conditions)
    $items = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter)
    $controls = [Collections.Generic.List[object]]::new()
    $target = $null
    foreach ($item in $items) {
        if ($item.Current.ProcessId -ne $ownerId -or $item.Current.IsPassword) { continue }
        $name = $item.Current.Name
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $type = TypeName $item
        if ($action -ne 'inspect') {
            if (![string]::Equals($name, $wanted, [StringComparison]::Ordinal)) { continue }
            if ($wantedType -and ![string]::Equals($type, $wantedType, [StringComparison]::OrdinalIgnoreCase)) { continue }
            CheckName $name
            if ($null -ne $target) { Finish ambiguous }
            $target = $item
            $matchedType = $type
            continue
        }
        $entry = State $item
        $entry.name = $name
        $entry.control_type = $type
        $entry.automation_id = $item.Current.AutomationId
        $entry.enabled = $item.Current.IsEnabled
        $entry.bounds = $null
        $rect = $item.Current.BoundingRectangle
        if (!$rect.IsEmpty) { $entry.bounds = [int[]]@($rect.Left, $rect.Top, $rect.Right, $rect.Bottom) }
        $controls.Add($entry)
        if ($controls.Count -ge 60) { break }
    }
    CheckWindow
    if ($action -eq 'inspect') { Finish controls @{controls = $controls.ToArray()} }
    if ($null -eq $target) { Finish missing }
    if ($matchedType -cnotin $writable) { Finish forbidden }
    $before = ReadValue $target
    $pattern = $null
    $patternId = switch -CaseSensitive ($action) {
        'invoke' { [Windows.Automation.InvokePattern]::Pattern }
        'toggle' { [Windows.Automation.TogglePattern]::Pattern }
        'select' { [Windows.Automation.SelectionItemPattern]::Pattern }
        'focus' { $null }
        default { Finish forbidden }
    }
    if ($null -ne $patternId -and !$target.TryGetCurrentPattern($patternId, [ref]$pattern)) { Finish unsupported }
    CheckWindow
    if ($target.Current.ProcessId -ne $ownerId -or $target.Current.IsPassword) { Finish forbidden }
    $actual = $target.Current.Name
    CheckName $actual
    if (![string]::Equals($actual, $wanted, [StringComparison]::Ordinal) -or (TypeName $target) -ne $matchedType) { Finish forbidden }
    if (!$target.Current.IsEnabled) { Finish disabled }
    if ($matchedType -eq 'Custom' -or $env:JARVIS_CU_EXPECTED) {
        $toggle = $null
        if (!$target.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle)) {
            if ($env:JARVIS_CU_EXPECTED) { Finish changed }
            Finish forbidden
        }
        $currentState = $toggle.Current.ToggleState.ToString()
        if ($env:JARVIS_CU_EXPECTED -and $currentState -cne $env:JARVIS_CU_EXPECTED) { Finish changed }
        if ($action -eq 'toggle') { $before = $currentState }
    }
    switch -CaseSensitive ($action) {
        'invoke' { $pattern.Invoke() }
        'toggle' { $pattern.Toggle() }
        'select' { $pattern.Select() }
        'focus'  { $target.SetFocus() }
    }
    # Invoking a button can destroy its originating view.
    $after = $null
    try { $after = ReadValue $target } catch {}
    Finish action @{before_state = $before; after_state = $after}
} catch {
    Finish error @{line=$_.InvocationInfo.ScriptLineNumber}
}
