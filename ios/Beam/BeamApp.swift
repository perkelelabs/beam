import SwiftUI

@main
struct BeamApp: App {
    @State private var model = BeamModel()

    var body: some Scene {
        WindowGroup {
            HomeView()
                .environment(model)
                .onOpenURL { url in
                    Task {
                        await model.handleIncomingURL(url)
                    }
                }
        }
    }
}
