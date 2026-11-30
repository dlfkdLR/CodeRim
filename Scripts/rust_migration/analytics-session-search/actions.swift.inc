if command == "press" || command == "set-search" {
    let wanted = CommandLine.arguments[4]
    var nodes = [AXUIElement]()
    walk(window, maxDepth: 24) { node,_ in
        let role = text(node, kAXRoleAttribute)
        if command == "set-search" {
            if role == "AXTextField" { nodes.append(node) }
        } else if ["AXButton", "AXRadioButton", "AXDisclosureTriangle"].contains(role) {
            let label = [text(node,kAXTitleAttribute),text(node,kAXDescriptionAttribute)]
            if label.contains(where: { $0 == wanted || $0.hasPrefix(wanted + ",") }) { nodes.append(node) }
        }
    }
    guard let first = nodes.first, nodes.count == 1 else { fail("Expected one " + wanted + ", found " + String(nodes.count)) }
    _ = AXUIElementPerformAction(first, "AXScrollToVisible" as CFString)
    if command == "press" {
        guard AXUIElementPerformAction(first, kAXPressAction as CFString) == .success else { fail("Could not press " + wanted) }
    } else {
        guard AXUIElementSetAttributeValue(first,kAXFocusedAttribute as CFString,kCFBooleanTrue) == .success else { fail("Could not focus search") }
        guard AXUIElementSetAttributeValue(first,kAXValueAttribute as CFString,wanted as CFString) == .success else { fail("Could not set search") }
    }
    exit(0)
}
