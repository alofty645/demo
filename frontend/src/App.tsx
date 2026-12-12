import { Routes, Route, Navigate } from 'react-router-dom'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Toaster } from '@/components/ui/sonner'
import { Layout } from '@/components/layout/Layout'
import { TableView } from '@/routes/TableView'

function App() {
  return (
    <TooltipProvider>
      <Layout>
        <Routes>
          <Route path="/" element={<Navigate to="/t/design-zones" replace />} />
          <Route path="/t/:slug" element={<TableView />} />
        </Routes>
      </Layout>
      <Toaster />
    </TooltipProvider>
  )
}

export default App
